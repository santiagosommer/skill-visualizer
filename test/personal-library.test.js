import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createStore } from '../lib/store.js';

const payload = (name) => ({ name, description: 'Review changes.', body: 'Read the complete diff.' });
const claude = { action: 'connect', client: 'claude' };
const codex = { action: 'connect', client: 'codex', evidence: { surface: 'cli', version: '1.2.3', status: 'confirmed' } };
const kiro = { action: 'connect', client: 'kiro', evidence: { surface: 'ide', version: '2.1', status: 'trial' } };
const explicit = (...clients) => ({ mode: 'explicit', clients });
const fixtureSkill = '---\nname: fixture\ndescription: Review changes.\n---\n\nRead the diff.';

async function reviewed(store, input, included = (row) => row.enabled && row.checked !== false) {
  const review = await store.reviewLibrary(input);
  return store.applyLibrary({ token: review.token, rows: review.rows.filter(included).map(({ id }) => id) });
}

async function fixture(t, configured = true) {
  const temporary = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), 'skill-visualizer-library-')));
  t.after(() => fs.rm(temporary, { recursive: true, force: true }));
  const homeDir = path.join(temporary, 'home');
  const dataDir = path.join(temporary, 'data');
  const location = (...parts) => path.join(homeDir, ...parts);
  await fs.mkdir(homeDir);
  const options = { homeDir, dataDir };
  const store = await createStore(options);
  if (configured) await reviewed(store, { action: 'create', path: '~/dotfiles/work/agents' });
  return { store, options, location, temporary };
}

async function put(file, text = fixtureSkill) {
  await fs.mkdir(path.dirname(file), { recursive: true });
  await fs.writeFile(file, text);
}

const missing = (file) => assert.rejects(fs.lstat(file), { code: 'ENOENT' });
const reviewStatus = (settings, id, client) =>
  settings.skills.find((skill) => skill.id === id).links.find((link) => link.client === client).status;

test('a configured library separates portable selection, native inventory, checked links and trial clients', async (t) => {
  const { store, location, options } = await fixture(t);
  const nativeFile = location('.claude/skills/native/SKILL.md');
  await put(nativeFile);
  const all = await store.createSkill(payload('all-clients'));
  const none = await store.createSkill({ ...payload('library-only'), selection: explicit() });
  const codexOnly = await store.createSkill({ ...payload('codex-only'), target: 'codex' });

  const review = await store.reviewLibrary(claude);
  assert.deepEqual(review.inventory, [{ name: 'native', path: path.dirname(nativeFile), kind: 'native' }]);
  assert.deepEqual(review.rows.map(({ id }) => id), ['client', `link:${all.id}:claude`]);
  await store.applyLibrary({ token: review.token, rows: ['client'] });
  assert.equal(await fs.readFile(nativeFile, 'utf8'), fixtureSkill);
  assert.equal((await store.overview()).skills.find(({ path }) => path === nativeFile).writable, false);
  await missing(location('.claude/skills/all-clients'));

  await reviewed(store, { action: 'reconcile', id: all.id });
  const original = location('dotfiles/work/agents/skills/all-clients');
  assert.equal(await fs.readlink(location('.claude/skills/all-clients')), original);
  const foreignLink = location('.claude/skills/library-only');
  await fs.symlink(location('dotfiles/work/agents/skills/library-only'), foreignLink, 'dir');
  assert.deepEqual((await store.reviewLibrary(claude)).inventory, [
    { name: 'library-only', path: foreignLink, kind: 'link' },
    { name: 'native', path: path.dirname(nativeFile), kind: 'native' }
  ]);
  await fs.unlink(foreignLink);
  await reviewed(store, codex);
  await reviewed(store, kiro);
  const newlyCreated = await store.createSkill(payload('new-defaults'));
  const settings = await store.librarySettings();
  assert.equal(settings.clients.find(({ id }) => id === 'kiro').automatic, false);
  assert.equal(reviewStatus(settings, newlyCreated.id, 'kiro'), 'missing');
  assert.equal(reviewStatus(settings, newlyCreated.id, 'codex'), 'owned');
  assert.equal(reviewStatus(settings, none.id, 'claude'), 'missing');
  assert.equal(reviewStatus(settings, codexOnly.id, 'claude'), 'missing');
  const trial = await store.reviewLibrary({ action: 'reconcile', id: newlyCreated.id });
  const trialRow = trial.rows.find(({ id }) => id.endsWith(':kiro'));
  assert.equal(trialRow.checked, false);
  await store.applyLibrary({ token: trial.token, rows: [trialRow.id] });
  assert.equal(await fs.readlink(location('.kiro/skills/new-defaults')), location('dotfiles/work/agents/skills/new-defaults'));
  await missing(location('.agents/skills'));
  const manifest = JSON.parse(await fs.readFile(location('dotfiles/work/agents/.skill-library.json'), 'utf8'));
  assert.deepEqual(manifest.skills.find(({ id }) => id === codexOnly.id).selection, explicit('codex'));
  assert.equal(JSON.stringify(manifest).includes(options.homeDir), false);
});

test('compatibility works without test details and the latest answer controls new links', async (t) => {
  const { store, location } = await fixture(t);
  const connect = (evidence) => reviewed(store, { action: 'connect', client: 'codex', evidence });
  await connect(codex.evidence);
  await connect({ status: 'trial', version: '2.0' });
  const profile = (await store.librarySettings()).clients.find(({ id }) => id === 'codex');
  assert.equal(profile.automatic, false);
  assert.equal(profile.evidence.cli.version, '1.2.3');
  assert.equal(profile.evidence.general.version, '2.0');
  await store.createSkill(payload('manual-link'));
  await missing(location('.codex/skills/manual-link'));
  await connect({ status: 'confirmed' });
  await store.createSkill(payload('automatic-link'));
  assert.equal(await fs.readlink(location('.codex/skills/automatic-link')), location('dotfiles/work/agents/skills/automatic-link'));
});

test('connecting adopts only the reviewed originals with their identity, history and client preference', async (t) => {
  const { store, location } = await fixture(t, false);
  const original = await store.createSkill({ ...payload('local-review'), target: 'codex' });
  const source = location('.codex/skills/local-review');
  const target = location('library/skills/local-review');
  await put(path.join(source, 'references/check.md'), 'Before');
  const file = await store.readFile(original.id, 'references/check.md');
  await store.saveFile({ id: original.id, file: 'references/check.md', version: file.version, content: 'After' });
  await store.metadata({ id: original.id, favorite: true });
  const skipped = location('.codex/skills/skip-this');
  await put(path.join(skipped, 'SKILL.md'));
  await reviewed(store, { action: 'create', path: '~/library' });
  await reviewed(store, claude);
  const input = { ...codex, importMode: 'client' };
  const review = await store.reviewLibrary(input);
  const adopt = review.rows.find((row) => row.id === `adopt:${original.id}`);
  assert.equal(adopt.path, source);
  assert.equal(adopt.target, target);
  assert.ok((await fs.lstat(source)).isDirectory());
  await missing(target);
  await store.applyLibrary({ token: review.token, rows: ['client', adopt.id] });
  assert.equal(await fs.readlink(source), target);
  assert.ok((await fs.lstat(skipped)).isDirectory());
  await missing(location('library/skills/skip-this'));
  await missing(location('.claude/skills/local-review'));
  const settings = await store.librarySettings();
  assert.deepEqual(settings.skills.find(({ id }) => id === original.id).selection, explicit('codex'));
  assert.equal(reviewStatus(settings, original.id, 'codex'), 'owned');
  assert.equal((await store.readFile(original.id, 'references/check.md')).content, 'After');
  assert.equal((await store.history(original.id, 'references/check.md')).revisions[0].content, 'Before');
  assert.equal((await store.overview()).skills.find(({ id }) => id === original.id).favorite, true);
  assert.equal((await store.reviewLibrary(codex)).inventory.some(({ path }) => path === source), false);
});

test('trial imports require a group choice, child links depend on it, and all follows future connections', async (t) => {
  const { store, location } = await fixture(t);
  await reviewed(store, claude);
  const source = location('.kiro/skills/share-later');
  await put(path.join(source, 'SKILL.md'));
  const input = { ...kiro, importMode: 'all' };
  const review = await store.reviewLibrary(input);
  const group = review.rows.find((row) => row.operation === 'adopt');
  const child = review.rows.find((row) => row.group === group.id);
  assert.equal(group.checked, false);
  assert.equal(child.path, location('.claude/skills/share-later'));
  await assert.rejects(store.applyLibrary({ token: review.token, rows: ['client', child.id] }), { status: 400 });
  await reviewed(store, input, ({ id }) => id === 'client');
  assert.ok((await fs.lstat(source)).isDirectory());
  assert.equal((await store.librarySettings()).skills.length, 0);
  await reviewed(store, { action: 'disconnect', client: 'kiro' });
  const next = await store.reviewLibrary(input);
  await store.applyLibrary({ token: next.token, rows: ['client', group.id, child.id] });
  const target = location('dotfiles/work/agents/skills/share-later');
  assert.equal(await fs.readlink(source), target);
  assert.equal(await fs.readlink(child.path), target);
  await missing(location('.codex/skills/share-later'));
  await reviewed(store, codex);
  const settings = await store.librarySettings();
  const skill = settings.skills[0];
  assert.deepEqual(skill.selection, { mode: 'all' });
  assert.equal(reviewStatus(settings, skill.id, 'codex'), 'owned');
  assert.equal(skill.links.every(({ runtime }) => runtime === 'unverified'), true);
});

test('explicit availability survives disconnect and reconnect, including the library-only choice', async (t) => {
  const { store, location } = await fixture(t);
  await reviewed(store, claude);
  const { id } = await store.createSkill(payload('toggle-clients'));
  const set = (selection) => reviewed(store, { action: 'policy', id, selection }, ({ enabled }) => enabled);
  await set(explicit('codex', 'kiro'));
  await missing(location('.claude/skills/toggle-clients'));
  await reviewed(store, codex);
  assert.equal(reviewStatus(await store.librarySettings(), id, 'codex'), 'owned');
  await reviewed(store, { action: 'disconnect', client: 'codex' });
  await missing(location('.codex/skills/toggle-clients'));
  await reviewed(store, codex);
  assert.equal(reviewStatus(await store.librarySettings(), id, 'codex'), 'owned');
  await set(explicit());
  await reviewed(store, kiro);
  assert.ok((await fs.lstat(location('dotfiles/work/agents/skills/toggle-clients'))).isDirectory());
  assert.equal((await store.librarySettings()).skills[0].links.every(({ status }) => status === 'missing'), true);
});

test('bulk connection leaves aliased, conflicting and nested originals in place and preserves foreign links', async (t) => {
  const { store, location } = await fixture(t);
  const native = location('.claude/skills');
  const library = location('dotfiles/work/agents/skills');
  await store.createSkill({ ...payload('collision'), selection: explicit() });
  await store.createSkill({ ...payload('foreign'), selection: explicit() });
  await put(path.join(native, 'COLLISION/SKILL.md'));
  await put(path.join(native, 'has-alias/SKILL.md'));
  await put(path.join(native, 'nested/SKILL.md'));
  await put(path.join(native, 'nested/child/SKILL.md'));
  await put(path.join(native, 'eligible/SKILL.md'));
  await fs.mkdir(location('.codex/skills'), { recursive: true });
  const alias = location('.codex/skills/has-alias');
  await fs.symlink(path.join(native, 'has-alias'), alias, 'dir');
  await fs.symlink(path.join(library, 'foreign'), path.join(native, 'foreign'), 'dir');
  await fs.symlink('missing', path.join(native, 'dangling'), 'dir');
  const review = await store.reviewLibrary({ ...claude, importMode: 'all' });
  assert.deepEqual(review.rows.filter(({ operation }) => operation === 'adopt').map(({ path: file }) => file), [path.join(native, 'eligible')]);
  assert.deepEqual(review.inventory.map(({ name }) => name).sort(), ['COLLISION', 'dangling', 'foreign', 'has-alias', 'nested'].sort());
  await store.applyLibrary({ token: review.token, rows: review.rows.filter(({ enabled }) => enabled).map(({ id }) => id) });
  assert.equal(await fs.readlink(path.join(native, 'eligible')), path.join(library, 'eligible'));
  for (const name of ['COLLISION', 'has-alias', 'nested']) assert.ok((await fs.lstat(path.join(native, name))).isDirectory());
  assert.equal(await fs.readlink(alias), path.join(native, 'has-alias'));
  assert.equal(await fs.readlink(path.join(native, 'foreign')), path.join(library, 'foreign'));
  assert.equal(await fs.readlink(path.join(native, 'dangling')), 'missing');
});

test('stale imported originals invalidate the batch before any chosen skill moves', async (t) => {
  const { store, location } = await fixture(t);
  const client = location('.claude/skills');
  await put(path.join(client, 'one/SKILL.md'));
  await put(path.join(client, 'two/SKILL.md'));
  const review = await store.reviewLibrary({ ...claude, importMode: 'client' });
  await fs.rename(path.join(client, 'two'), location('displaced'));
  await fs.symlink(location('displaced'), path.join(client, 'two'), 'dir');
  await assert.rejects(store.applyLibrary({ token: review.token, rows: review.rows.filter(({ enabled }) => enabled).map(({ id }) => id) }), { code: 'STALE_REVIEW' });
  assert.ok((await fs.lstat(path.join(client, 'one'))).isDirectory());
  assert.equal(await fs.readlink(path.join(client, 'two')), location('displaced'));
  assert.equal((await store.librarySettings()).clients.some(({ connected }) => connected), false);
  assert.deepEqual(await fs.readdir(location('dotfiles/work/agents/skills')), []);
});

test('changes to skipped originals or optional links never move a skipped skill or unlink a foreign entry', async (t) => {
  const { store, location } = await fixture(t);
  await reviewed(store, codex);
  const client = location('.claude/skills');
  await put(path.join(client, 'included/SKILL.md'));
  await put(path.join(client, 'skipped/SKILL.md'));
  const review = await store.reviewLibrary({ ...claude, importMode: 'all' });
  const group = review.rows.find((row) => row.operation === 'adopt' && row.label === 'included');
  const child = review.rows.find((row) => row.group === group.id);
  await put(path.join(client, 'skipped/new-file.md'), 'External edit');
  await put(path.join(child.path, 'occupied.txt'), 'External file');
  const applied = await store.applyLibrary({ token: review.token, rows: ['client', group.id, child.id] });
  assert.deepEqual(applied.pending, [child.id]);
  const settings = await store.librarySettings();
  assert.equal(settings.skills.length, 1);
  assert.equal(reviewStatus(settings, settings.skills[0].id, 'claude'), 'owned');
  assert.equal(reviewStatus(settings, settings.skills[0].id, 'codex'), 'conflict');
  assert.equal(await fs.readFile(path.join(child.path, 'occupied.txt'), 'utf8'), 'External file');
  assert.equal(await fs.readFile(path.join(client, 'skipped/new-file.md'), 'utf8'), 'External edit');
  await missing(location('dotfiles/work/agents/skills/skipped'));
});

test('an external edit during a multi-skill move rolls back earlier moves and preserves the edit', async (t) => {
  const { options, location } = await fixture(t);
  const client = location('.claude/skills');
  for (const name of ['first', 'second']) await put(path.join(client, name, 'SKILL.md'));
  const store = await createStore({
    ...options,
    transactionCheckpoint: async (phase) => {
      if (phase === 'move') await put(path.join(client, 'second/external.md'), 'Someone else is editing');
    }
  });
  await assert.rejects(reviewed(store, { ...claude, importMode: 'client' }), { status: 409 });
  const settings = await store.librarySettings();
  assert.equal(settings.recovery, null);
  assert.equal(settings.clients.some(({ connected }) => connected), false);
  assert.deepEqual(settings.skills, []);
  for (const name of ['first', 'second']) {
    assert.ok((await fs.lstat(path.join(client, name))).isDirectory());
    assert.equal(await fs.readFile(path.join(client, name, 'SKILL.md'), 'utf8'), fixtureSkill);
  }
  assert.equal(await fs.readFile(path.join(client, 'second/external.md'), 'utf8'), 'Someone else is editing');
});

test('opening a copied manifest on another device keeps stable IDs and never installs links', async (t) => {
  const { store, location, temporary } = await fixture(t);
  const created = await store.createSkill(payload('portable-review'));
  await store.metadata({ id: created.id, favorite: true });
  const secondHome = path.join(temporary, 'second-home');
  await fs.mkdir(secondHome);
  await fs.cp(location('dotfiles/work/agents'), path.join(secondHome, 'library'), { recursive: true });
  await put(path.join(secondHome, '.claude/skills/unshared/SKILL.md'));
  const second = await createStore({ homeDir: secondHome, dataDir: path.join(temporary, 'second-data') });
  await reviewed(second, { action: 'open', path: '~/library' });
  const item = (await second.overview()).skills.find(({ id }) => id === created.id);
  assert.equal(item.path, path.join(secondHome, 'library/skills/portable-review/SKILL.md'));
  assert.equal(item.favorite, false);
  await missing(path.join(secondHome, '.claude/skills/portable-review'));
  assert.equal((await second.librarySettings()).clients.every(({ connected }) => !connected), true);
});

test('manual folders are review-only and registration preserves their provisional identity', async (t) => {
  const { store, location } = await fixture(t);
  const file = location('dotfiles/work/agents/skills/manual-review/SKILL.md');
  await put(file);
  const original = (await store.overview()).skills.find(({ path }) => path === file);
  assert.equal(original.library.status, 'pending');
  assert.equal(original.writable, false);
  await assert.rejects(store.saveFile({ id: original.id, file: 'SKILL.md', version: original.hash, content: 'Change' }), { status: 403 });
  await reviewed(store, { action: 'register', id: original.id, selection: explicit() });
  const known = (await store.overview()).skills.find(({ path }) => path === file);
  assert.equal(known.library.status, 'registered');
  assert.equal(known.id, original.id);
  assert.equal(known.writable, true);
});

test('legacy adoption requires exact alias review and keeps supporting files, history and metadata with the original', async (t) => {
  const { store, location } = await fixture(t, false);
  const legacy = await store.createSkill(payload('legacy-review'));
  const folder = location('.agents/skills/legacy-review');
  const alias = location('.claude/skills/legacy-review');
  const support = path.join(folder, 'references', 'checklist.md');
  await put(support, 'First');
  await put(path.join(folder, 'dist', 'retained.txt'), 'Keep this file');
  await fs.symlink('references/checklist.md', path.join(folder, 'checklist-link'));
  const old = await store.readFile(legacy.id, 'references/checklist.md');
  await store.saveFile({ id: legacy.id, file: 'references/checklist.md', version: old.version, content: 'Second' });
  await store.metadata({ id: legacy.id, favorite: true, category: 'Review' });
  await reviewed(store, { action: 'create', path: '~/library' });
  await reviewed(store, claude);
  await assert.rejects(store.reviewLibrary({ action: 'adopt', id: legacy.id }), { code: 'LIBRARY_CONFLICT' });
  const review = await store.reviewLibrary({ action: 'adopt', id: legacy.id, migrateAliases: true });
  assert.equal(review.rows.find(({ path }) => path === alias).checked, false);
  await assert.rejects(store.applyLibrary({ token: review.token, rows: ['skill'] }), { status: 400 });
  await reviewed(store, { action: 'adopt', id: legacy.id, migrateAliases: true }, ({ enabled }) => enabled);
  const target = location('library/skills/legacy-review');
  assert.equal(await fs.readlink(alias), target);
  assert.equal(await fs.readlink(path.join(target, 'checklist-link')), 'references/checklist.md');
  assert.equal(await fs.readFile(path.join(target, 'dist/retained.txt'), 'utf8'), 'Keep this file');
  await missing(folder);
  await put(path.join(folder, 'SKILL.md'));
  const skills = (await store.overview()).skills;
  assert.equal(skills.find((skill) => skill.path === path.join(target, 'SKILL.md')).id, legacy.id);
  assert.notEqual(skills.find((skill) => skill.path === path.join(folder, 'SKILL.md')).id, legacy.id);
  assert.equal(skills.find(({ id }) => id === legacy.id).favorite, true);
  assert.equal((await store.history(legacy.id, 'references/checklist.md')).revisions[0].content, 'First');
});

test('foreign, dangling, and replaced links stay untouched while remaining safe rows proceed', async (t) => {
  const { store, location } = await fixture(t);
  const first = await store.createSkill(payload('same-target'));
  const second = await store.createSkill(payload('dangling'));
  const third = await store.createSkill(payload('changed-after-review'));
  const fourth = await store.createSkill(payload('safe-skill'));
  const directory = location('.claude/skills');
  await fs.mkdir(directory, { recursive: true });
  const firstTarget = location('dotfiles/work/agents/skills/same-target');
  await fs.symlink(firstTarget, path.join(directory, 'same-target'));
  await fs.symlink('missing-target', path.join(directory, 'dangling'));
  const review = await store.reviewLibrary(claude);
  await put(path.join(directory, 'changed-after-review/SKILL.md'));
  const result = await store.applyLibrary({ token: review.token, rows: review.rows.filter(({ enabled }) => enabled).map(({ id }) => id) });
  assert.deepEqual(result.pending, [`link:${third.id}:claude`]);
  const settings = await store.librarySettings();
  assert.equal(reviewStatus(settings, first.id, 'claude'), 'foreign-matching');
  assert.equal(reviewStatus(settings, second.id, 'claude'), 'conflict');
  assert.equal(reviewStatus(settings, fourth.id, 'claude'), 'owned');
  const replaced = path.join(directory, 'safe-skill');
  const target = await fs.readlink(replaced);
  await fs.unlink(replaced);
  await fs.symlink(target, replaced);
  await reviewed(store, { action: 'disconnect', client: 'claude' });
  assert.equal(await fs.readlink(replaced), target);
  assert.equal(await fs.readlink(path.join(directory, 'same-target')), firstTarget);
  assert.equal(await fs.readlink(path.join(directory, 'dangling')), 'missing-target');
});

test('relocation moves reviewed assets, preserves siblings and restores archives under the current root', async (t) => {
  const { store, location } = await fixture(t);
  const retired = await store.createSkill(payload('retired-review'));
  const active = await store.createSkill(payload('active-review'));
  await put(location('dotfiles/work/agents/README.md'), 'Keep at original root.');
  await put(location('dotfiles/work/agents/skills/custom.txt'), 'Keep with its owner.');
  await reviewed(store, claude, ({ id }) => id !== `link:${retired.id}:claude`);
  const archive = await store.retireSkill({ id: retired.id });
  await reviewed(store, { action: 'relocate', path: '~/moved' });
  assert.equal(await fs.readFile(location('dotfiles/work/agents/README.md'), 'utf8'), 'Keep at original root.');
  assert.equal(await fs.readFile(location('dotfiles/work/agents/skills/custom.txt'), 'utf8'), 'Keep with its owner.');
  await missing(location('dotfiles/work/agents/.skill-library.json'));
  assert.equal(await fs.readlink(location('.claude/skills/active-review')), location('moved/skills/active-review'));
  assert.equal((await store.overview()).skills.find(({ id }) => id === active.id).path, location('moved/skills/active-review/SKILL.md'));
  await store.restoreSkill({ archiveId: archive.id });
  assert.equal((await store.overview()).skills.find(({ id }) => id === retired.id).path, location('moved/skills/retired-review/SKILL.md'));
  await missing(location('.claude/skills/retired-review'));
});

test('unsafe and invalid manifests, stale relocations and client parent replacements fail before modifying sources', async (t) => {
  const { store, location } = await fixture(t);
  const original = location('dotfiles/work/agents/skills/unchanged');
  const id = (await store.createSkill(payload('unchanged'))).id;
  const cases = [
    { version: 2, id: 'new-library', skills: [] },
    { version: 1, id: '__proto__', skills: [] },
    { version: 1, id: 'new-library', skills: [{ id, path: 'skills/../other', selection: explicit() }] },
    { version: 1, id: 'new-library', skills: [
      { id: 'a', path: 'skills/duplicate', selection: explicit() },
      { id: 'b', path: 'skills/DUPLICATE', selection: explicit() }
    ] },
  ];
  for (const manifest of cases) {
    await put(location('invalid/.skill-library.json'), JSON.stringify(manifest));
    await fs.mkdir(location('invalid/skills'), { recursive: true });
    await assert.rejects(store.reviewLibrary({ action: 'open', path: '~/invalid' }), { code: 'INVALID_MANIFEST' });
  }
  await assert.rejects(store.reviewLibrary({ action: 'create', path: '~/.codex/library' }), { status: 400 });
  await assert.rejects(store.reviewLibrary({ action: 'create', path: '~/unused/synced/library' }), { status: 400 });
  const move = await store.reviewLibrary({ action: 'relocate', path: '~/moved' });
  await put(path.join(original, 'new-reference.md'));
  await assert.rejects(store.applyLibrary({ token: move.token, rows: move.rows.map(({ id }) => id) }), { code: 'STALE_REVIEW' });
  await missing(location('moved'));
  await fs.mkdir(location('.claude/skills'), { recursive: true });
  const connect = await store.reviewLibrary(claude);
  await fs.rename(location('.claude/skills'), location('.claude/old-skills'));
  await fs.mkdir(location('.claude/skills'));
  await assert.rejects(store.applyLibrary({ token: connect.token, rows: connect.rows.map(({ id }) => id) }), { code: 'STALE_REVIEW' });
  await missing(location('.claude/skills/unchanged'));
});

test('a second stale store cannot overwrite durable link ownership or ordinary metadata', async (t) => {
  const { store, options, location } = await fixture(t);
  const skill = await store.createSkill(payload('shared-state'));
  const stale = await createStore(options);
  await reviewed(store, claude);
  await assert.rejects(stale.createSkill(payload('stale-create')), { code: 'STALE_DEVICE_STATE' });
  await assert.rejects(stale.metadata({ id: skill.id, favorite: true }), { code: 'STALE_DEVICE_STATE' });
  const reloaded = await createStore(options);
  assert.equal(reviewStatus(await reloaded.librarySettings(), skill.id, 'claude'), 'owned');
  await missing(location('dotfiles/work/agents/skills/stale-create'));
});

const crashScript = `
import { createStore } from './lib/store.js';
const [homeDir, dataDir, crashPoint, input, occurrence] = process.argv.slice(1);
let remaining = Number(occurrence);
const store = await createStore({
  homeDir, dataDir,
  transactionCheckpoint: (phase) => {
    if (crashPoint === 'rollback:unlink' && phase === 'link') throw new Error('Force rollback');
    if (phase === crashPoint && --remaining === 0) process.kill(process.pid, 'SIGKILL');
  }
});
const review = await store.reviewLibrary(JSON.parse(input));
await store.applyLibrary({token: review.token, rows: review.rows.filter(({ enabled }) => enabled).map(({ id }) => id)});
`;

async function crashDuring(options, input, phase, occurrence = 1) {
  const child = spawn(process.execPath, [
    '--input-type=module', '-e', crashScript, options.homeDir, options.dataDir, phase, JSON.stringify(input), String(occurrence)
  ], { stdio: 'inherit' });
  const [exit, signal] = await once(child, 'exit');
  assert.equal(exit, null);
  assert.equal(signal, 'SIGKILL');
}

for (const phase of ['move', 'manifest', 'link', 'commit']) {
  test(`restart ${phase === 'commit' ? 'finishes' : 'rolls back'} relocation after process death at ${phase}`, async (t) => {
    const { store, options, location } = await fixture(t);
    const skill = await store.createSkill(payload('crash-test'));
    await reviewed(store, claude);
    await crashDuring(options, { action: 'relocate', path: '~/moved' }, phase);
    const reopened = await createStore(options);
    const current = phase === 'commit' ? location('moved') : location('dotfiles/work/agents');
    const alternate = phase === 'commit' ? location('dotfiles/work/agents') : location('moved');
    const settings = await reopened.librarySettings();
    assert.equal(settings.recovery, null);
    assert.equal(settings.root, current);
    assert.equal(reviewStatus(settings, skill.id, 'claude'), 'owned');
    assert.equal(await fs.readlink(location('.claude/skills/crash-test')), path.join(current, 'skills/crash-test'));
    await missing(path.join(alternate, '.skill-library.json'));
    await missing(path.join(options.dataDir, 'library-operation.json'));
  });
}

for (const [phase, occurrence] of [['move', 2], ['link', 1], ['commit', 1]]) {
  test(`bulk import restart at ${phase} preserves the originals and coherent client ownership`, async (t) => {
    const { options, location } = await fixture(t);
    const names = ['first-import', 'second-import'];
    for (const name of names) await put(location('.claude/skills', name, 'SKILL.md'));
    await crashDuring(options, { ...claude, importMode: 'client' }, phase, occurrence);
    const reopened = await createStore(options);
    const settings = await reopened.librarySettings();
    const committed = phase === 'commit';
    assert.equal(settings.recovery, null);
    assert.equal(settings.clients.find(({ id }) => id === 'claude').connected, committed);
    assert.equal(settings.skills.length, committed ? names.length : 0);
    for (const name of names) {
      const source = location('.claude/skills', name);
      const target = location('dotfiles/work/agents/skills', name);
      assert.equal(await fs.readFile(path.join(source, 'SKILL.md'), 'utf8'), fixtureSkill);
      if (committed) {
        const item = settings.skills.find((skill) => skill.name === name);
        assert.equal(reviewStatus(settings, item.id, 'claude'), 'owned');
        assert.equal(await fs.readlink(source), target);
      } else {
        assert.ok((await fs.lstat(source)).isDirectory());
        await missing(target);
      }
    }
    await missing(path.join(options.dataDir, 'library-operation.json'));
  });
}

test('disconnect reviews ledger-owned links for entries removed from a synced manifest', async (t) => {
  const { store, location } = await fixture(t);
  await reviewed(store, claude);
  const skill = await store.createSkill(payload('removed-on-disk'));
  const manifestPath = location('dotfiles/work/agents/.skill-library.json');
  const manifest = JSON.parse(await fs.readFile(manifestPath, 'utf8'));
  await fs.writeFile(manifestPath, JSON.stringify({ ...manifest, skills: [] }));
  await fs.rm(location('dotfiles/work/agents/skills/removed-on-disk'), { recursive: true });
  const review = await store.reviewLibrary({ action: 'disconnect', client: 'claude' });
  assert.ok(review.rows.some(({ id, operation, required }) => id === `link:${skill.id}:claude` && operation === 'remove' && required));
  await assert.rejects(store.applyLibrary({ token: review.token, rows: ['client'] }), { status: 400 });
  assert.equal((await fs.lstat(location('.claude/skills/removed-on-disk'))).isSymbolicLink(), true);
  await reviewed(store, { action: 'disconnect', client: 'claude' });
  await missing(location('.claude/skills/removed-on-disk'));
});

test('restart preserves external additions to an installed folder after an interrupted transaction', async (t) => {
  const { options, location } = await fixture(t);
  const script = `
    import { createStore } from './lib/store.js';
    const [homeDir, dataDir] = process.argv.slice(1);
    const store = await createStore({
      homeDir, dataDir,
      transactionCheckpoint: (phase) => {
        if (phase === 'install') process.kill(process.pid, 'SIGKILL');
      }
    });
    await store.createSkill({ name: 'interrupted-install', description: 'Review', body: 'Read files' });
  `;
  const child = spawn(process.execPath, ['--input-type=module', '-e', script, options.homeDir, options.dataDir], { stdio: 'inherit' });
  assert.deepEqual(await once(child, 'exit'), [null, 'SIGKILL']);
  const added = location('dotfiles/work/agents/skills/interrupted-install/new.txt');
  await put(added, 'New file from another editor.');
  const reopened = await createStore(options);
  assert.match((await reopened.librarySettings()).recovery, /Recovery paused/);
  assert.equal(await fs.readFile(added, 'utf8'), 'New file from another editor.');
  await assert.rejects(reopened.createSkill(payload('after-block')), { code: 'RECOVERY_BLOCKED' });
});

test('a library switch resets the progressive catalog and leaves the earlier aliases intact', async (t) => {
  const { store, location } = await fixture(t);
  await reviewed(store, claude);
  const first = await store.createSkill(payload('first-library'));
  const oldAlias = location('.claude/skills/first-library');
  const original = await fs.readlink(oldAlias);
  function scan() {
    return new Promise((resolve) => {
      let revision;
      const poll = () => {
        const result = store.catalog({ revision });
        revision = result.scan.revision;
        if (result.scan.status === 'complete') resolve(store.catalog({}));
        else setImmediate(poll);
      };
      poll();
    });
  }
  assert.equal((await scan()).skills.some(({ id }) => id === first.id), true);
  await reviewed(store, { action: 'create', path: '~/second-library' });
  const second = store.refreshCatalog();
  assert.deepEqual(second.skills, []);
  const available = (await scan()).skills.find(({ path }) => path.endsWith('/first-library/SKILL.md'));
  assert.equal(available.writable, false);
  assert.equal(available.library.adoptable, false);
  await assert.rejects(store.reviewLibrary({ action: 'adopt', id: available.id }), { status: 403 });
  assert.equal(await fs.readlink(oldAlias), original);
});

test('relocation pauses for a missing registered original and preserves its unchanged link', async (t) => {
  const { store, location } = await fixture(t);
  await reviewed(store, claude);
  await store.createSkill(payload('missing-original'));
  const original = location('dotfiles/work/agents/skills/missing-original');
  await fs.rename(original, location('temporarily-moved'));
  await assert.rejects(store.reviewLibrary({ action: 'relocate', path: '~/new' }), {
    code: 'LIBRARY_CONFLICT', message: /Restore the registered skill folder/
  });
  assert.equal(await fs.readlink(location('.claude/skills/missing-original')), original);
  await missing(location('new'));
});

test('library relocation restores the original and links when committing device state fails', async (t) => {
  const { store, options, location } = await fixture(t);
  await reviewed(store, claude);
  const skill = await store.createSkill(payload('persist-failure'));
  const stateFile = path.join(options.dataDir, 'state.json');
  const backup = stateFile + '.backup';
  const writer = await createStore({
    ...options,
    transactionCheckpoint: async (phase) => {
      if (phase !== 'link') return;
      await fs.rename(stateFile, backup);
      await fs.mkdir(stateFile);
    }
  });
  try {
    await assert.rejects(reviewed(writer, { action: 'relocate', path: '~/moved' }));
  } finally {
    await fs.rmdir(stateFile);
    await fs.rename(backup, stateFile);
  }
  const reopened = await createStore(options);
  assert.equal((await reopened.librarySettings()).recovery, null);
  assert.equal(reviewStatus(await reopened.librarySettings(), skill.id, 'claude'), 'owned');
  assert.equal(await fs.readlink(location('.claude/skills/persist-failure')), location('dotfiles/work/agents/skills/persist-failure'));
  await missing(location('moved'));
});

test('restart can repeat an inverse link step interrupted before its journal update', async (t) => {
  const { store, options, location } = await fixture(t);
  await reviewed(store, claude);
  const skill = await store.createSkill(payload('inverse-checkpoint'));
  await crashDuring(options, { action: 'relocate', path: '~/moved' }, 'rollback:unlink');
  const reopened = await createStore(options);
  assert.equal((await reopened.librarySettings()).recovery, null);
  assert.equal(reviewStatus(await reopened.librarySettings(), skill.id, 'claude'), 'owned');
  assert.equal(await fs.readlink(location('.claude/skills/inverse-checkpoint')), location('dotfiles/work/agents/skills/inverse-checkpoint'));
  await missing(location('moved'));
});
