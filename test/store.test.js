import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { createStore } from '../lib/store.js';

async function setup(t) {
  const root = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), 'skill-store-test-')));
  const homeDir = path.join(root, 'home');
  const dataDir = path.join(root, 'data');
  await fs.mkdir(homeDir);
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  const store = await createStore({ homeDir, dataDir });
  return { store, homeDir, dataDir, root };
}

async function write(file, content) { await fs.mkdir(path.dirname(file), { recursive: true }); await fs.writeFile(file, content); }
const fixture = (name = 'example') => `---\nname: ${name}\ndescription: A skill to review code\n---\n\n# Review\nCheck the result.\n`;
const create = store => store.createSkill({ name: 'review-code', description: 'Review code changes', body: '# Review\nInspect each changed file.', target: 'shared' });

test('Claude plugin cache is discovered as readonly even through a personal alias', async t => {
  const { store, homeDir } = await setup(t);
  const folder = path.join(homeDir, '.claude/plugins/cache/provider/tool/1/skills/review');
  await write(path.join(folder, 'SKILL.md'), fixture('claude-review'));
  await fs.mkdir(path.join(homeDir, '.agents/skills'), { recursive: true });
  await fs.symlink(folder, path.join(homeDir, '.agents/skills/review'));
  const inventory = await store.overview();
  assert.equal(inventory.skills.length, 1);
  const item = inventory.skills[0];
  assert.equal(item.writable, false);
  assert.equal(item.scope, 'plugin');
  await assert.rejects(store.retireSkill({ id: item.id }), { status: 403 });
});

test('shared creation discovers one original with two locations and persistent metadata', async t => {
  const { store, homeDir, dataDir } = await setup(t);
  const { id } = await create(store);
  const overview = await store.overview();
  assert.equal(overview.skills.length, 1);
  assert.equal(overview.skills[0].locations.length, 2);
  assert.equal(overview.skills[0].id, id);
  assert.equal(await fs.realpath(path.join(homeDir, '.claude/skills/review-code')), path.join(homeDir, '.agents/skills/review-code'));
  await store.metadata({ id, category: 'Engineering', tags: ['review', 'review'], favorite: true });
  const reopened = await createStore({ homeDir, dataDir });
  assert.deepEqual((await reopened.overview()).skills[0].tags, ['review']);
  assert.equal((await reopened.overview()).skills[0].favorite, true);
  await assert.rejects(create(store), { status: 409 });
});

test('edits preserve original links, retain history and detect external changes', async t => {
  const { store, homeDir } = await setup(t);
  const { id } = await create(store);
  const first = await store.readFile(id, 'SKILL.md');
  const second = await store.saveFile({ id, file: 'SKILL.md', content: first.content + '\nUpdated', version: first.version });
  assert.notEqual(second.version, first.version);
  assert.equal((await fs.lstat(path.join(homeDir, '.claude/skills/review-code'))).isSymbolicLink(), true);
  const history = await store.history(id, 'SKILL.md');
  assert.equal(history.revisions[0].content, first.content);
  const restored = await store.restoreFile({ id, file: 'SKILL.md', revision: history.revisions[0].id, version: second.version });
  assert.equal(restored.content, first.content);
  await fs.writeFile(restored.path, first.content + '\nExternal');
  await assert.rejects(store.saveFile({ id, file: 'SKILL.md', content: 'stale', version: restored.version }), error => error.status === 409 && error.code === 'CONFLICT' && error.current.content.endsWith('External'));
});

test('serial writes cannot both overwrite the same version', async t => {
  const { store } = await setup(t);
  const { id } = await create(store);
  const current = await store.readFile(id, 'SKILL.md');
  const results = await Promise.allSettled(['one', 'two'].map(text => store.saveFile({ id, file: 'SKILL.md', content: current.content + text, version: current.version })));
  assert.equal(results.filter(result => result.status === 'fulfilled').length, 1);
  assert.equal(results.filter(result => result.status === 'rejected' && result.reason.status === 409).length, 1);
});

test('file boundaries reject traversal, external links and binary text reads', async t => {
  const { store, homeDir } = await setup(t);
  const { id } = await create(store);
  const skill = path.join(homeDir, '.agents/skills/review-code');
  await write(path.join(homeDir, 'private.txt'), 'private');
  await fs.symlink(path.join(homeDir, 'private.txt'), path.join(skill, 'external.txt'));
  await fs.writeFile(path.join(skill, 'image.bin'), Buffer.from([0, 1, 2]));
  await assert.rejects(store.readFile(id, '../private.txt'), { status: 400 });
  await assert.rejects(store.readFile(id, '/etc/passwd'), { status: 400 });
  await assert.rejects(store.readFile(id, 'external.txt'), { status: 403 });
  await assert.rejects(store.readFile(id, 'image.bin'), { status: 415 });
  assert.ok(!(await store.detail(id)).files.some(file => file.path === 'external.txt'));
});

test('readonly managed skills can be copied with references and assets', async t => {
  const { store, homeDir, dataDir } = await setup(t);
  const managed = path.join(homeDir, '.codex/plugins/cache/provider/package/1/skills/review');
  await write(path.join(managed, 'SKILL.md'), fixture('review'));
  await write(path.join(managed, 'references/checks.md'), 'Checks');
  await write(path.join(managed, 'assets/icon.bin'), Buffer.from([0, 2, 4]));
  const item = (await store.overview()).skills[0];
  assert.equal(item.writable, false);
  const current = await store.readFile(item.id, 'SKILL.md');
  await assert.rejects(store.saveFile({ id: item.id, file: 'SKILL.md', content: 'bad', version: current.version }), { status: 403 });
  const copied = await store.copySkill({ id: item.id, name: 'my-review', target: 'shared' });
  const detail = await store.detail(copied.id);
  assert.equal(detail.item.name, 'my-review');
  assert.equal(detail.item.writable, true);
  assert.equal(detail.item.copiedFrom.name, item.name);
  assert.equal(detail.item.copiedFrom.path, item.path);
  assert.equal(detail.item.copiedFrom.source, item.source);
  assert.ok(Number.isFinite(Date.parse(detail.item.copiedFrom.copiedAt)));
  await store.metadata({ id: copied.id, favorite: true });
  const reopened = await createStore({ homeDir, dataDir });
  assert.deepEqual((await reopened.detail(copied.id)).item.copiedFrom, detail.item.copiedFrom);
  assert.deepEqual(detail.files.map(file => file.path).sort(), ['SKILL.md', 'assets/icon.bin', 'references/checks.md']);
  assert.deepEqual(await fs.readFile(path.join(homeDir, '.agents/skills/my-review/assets/icon.bin')), Buffer.from([0, 2, 4]));
});

test('copy rejects external resource links and rolls back partial files', async t => {
  const { store, homeDir } = await setup(t);
  const { id } = await create(store);
  await write(path.join(homeDir, 'private.txt'), 'private');
  await fs.symlink(path.join(homeDir, 'private.txt'), path.join(homeDir, '.agents/skills/review-code/private.txt'));
  await assert.rejects(store.copySkill({ id, name: 'unsafe-copy', target: 'shared' }), { status: 403 });
  await assert.rejects(fs.stat(path.join(homeDir, '.agents/skills/unsafe-copy')), { code: 'ENOENT' });
});

test('retire and restore preserve shared aliases, metadata and original files', async t => {
  const { store, homeDir } = await setup(t);
  const { id } = await create(store);
  await store.metadata({ id, favorite: true });
  const before = await store.readFile(id, 'SKILL.md');
  const archive = await store.retireSkill({ id });
  assert.equal((await store.overview()).skills.length, 0);
  assert.equal((await store.overview()).archives.length, 1);
  await assert.rejects(fs.lstat(path.join(homeDir, '.claude/skills/review-code')), { code: 'ENOENT' });
  const restored = await store.restoreSkill({ archiveId: archive.id });
  assert.equal(restored.id, id);
  assert.equal((await store.overview()).skills[0].favorite, true);
  assert.equal((await store.overview()).archives.length, 0);
  assert.equal((await store.readFile(id, 'SKILL.md')).content, before.content);
  assert.equal((await fs.lstat(path.join(homeDir, '.claude/skills/review-code'))).isSymbolicLink(), true);
});

test('restore refuses occupied destinations without losing retired files', async t => {
  const { store } = await setup(t);
  const { id } = await create(store);
  const archive = await store.retireSkill({ id });
  await create(store);
  await assert.rejects(store.restoreSkill({ archiveId: archive.id }), { status: 409 });
  assert.equal((await store.overview()).archives.length, 1);
  assert.equal((await store.overview()).skills.length, 1);
});

test('projects expose directly editable skills and scoped instruction files', async t => {
  const { store, homeDir } = await setup(t);
  const projectPath = path.join(homeDir, 'my-project');
  await write(path.join(projectPath, '.claude/skills/project-review/SKILL.md'), fixture('project-review'));
  await write(path.join(projectPath, 'AGENTS.md'), '# Project');
  await write(path.join(projectPath, 'src/CLAUDE.md'), '# Module');
  const project = await store.addProject({ path: projectPath });
  const overview = await store.overview();
  assert.equal(overview.instructions.length, 2);
  assert.equal(overview.skills[0].scope, 'project');
  assert.equal(overview.skills[0].projectId, project.id);
  const item = overview.instructions.find(item => item.name === 'AGENTS.md');
  const current = await store.readFile(item.id, 'AGENTS.md');
  await store.saveFile({ id: item.id, file: 'AGENTS.md', content: '# Updated project', version: current.version });
  assert.equal(await fs.readFile(path.join(projectPath, 'AGENTS.md'), 'utf8'), '# Updated project');
  await assert.rejects(store.retireSkill({ id: overview.skills[0].id }), { status: 403 });
  const made = await store.createInstruction({ scope: 'project', client: 'codex', projectId: project.id, directory: 'src', content: '# Source instructions' });
  assert.equal((await store.detail(made.id)).item.name, 'AGENTS.md');
  await assert.rejects(store.createInstruction({ scope: 'project', client: 'codex', projectId: project.id, directory: '../', content: 'escape' }), { status: 400 });
});

test('global linked instructions preserve their target and are deduplicated', async t => {
  const { store, homeDir } = await setup(t);
  const original = path.join(homeDir, 'dotfiles/AGENTS.md');
  await write(original, '# Shared instructions');
  await fs.mkdir(path.join(homeDir, '.claude'));
  await fs.symlink(original, path.join(homeDir, '.claude/CLAUDE.md'));
  const item = (await store.overview()).instructions[0];
  const current = await store.readFile(item.id, 'AGENTS.md');
  await store.saveFile({ id: item.id, file: 'AGENTS.md', content: '# Edited', version: current.version });
  assert.equal(await fs.readFile(original, 'utf8'), '# Edited');
  assert.equal((await fs.lstat(path.join(homeDir, '.claude/CLAUDE.md'))).isSymbolicLink(), true);
  await assert.rejects(store.createInstruction({ scope: 'global', client: 'claude', content: 'overwrite' }), { status: 409 });
});

test('system and synced skills are readonly and duplicate content explains matches', async t => {
  const { store, homeDir } = await setup(t);
  await write(path.join(homeDir, '.codex/skills/.system/system-skill/SKILL.md'), fixture());
  await write(path.join(homeDir, '.claude/skills/synced/other/SKILL.md'), fixture());
  const overview = await store.overview();
  assert.equal(overview.skills.length, 2);
  assert.equal(overview.skills.every(item => !item.writable), true);
  const detail = await store.detail(overview.skills[0].id);
  assert.equal(detail.similarities[0].score, 1);
  assert.match(detail.similarities[0].reason, /SKILL.md/);
});

test('individual SKILL.md symlink cannot expose or retire an unrelated directory', async t => {
  const { store, homeDir } = await setup(t);
  const target = path.join(homeDir, 'documents/workflow.md');
  await write(target, fixture('linked'));
  await write(path.join(homeDir, 'documents/unrelated.txt'), 'keep this');
  const location = path.join(homeDir, '.agents/skills/linked/SKILL.md');
  await fs.mkdir(path.dirname(location), { recursive: true });
  await fs.symlink(target, location);
  const overview = await store.overview();
  assert.equal(overview.skills.length, 0);
  assert.ok(overview.warnings.some(warning => warning.includes('individually linked')));
  assert.equal(await fs.readFile(path.join(homeDir, 'documents/unrelated.txt'), 'utf8'), 'keep this');
  assert.equal(await fs.readFile(target, 'utf8'), fixture('linked'));
});

test('invalid UTF-8 is rejected without rewriting bytes', async t => {
  const { store, homeDir } = await setup(t);
  const { id } = await create(store);
  const file = path.join(homeDir, '.agents/skills/review-code/invalid.txt');
  await fs.writeFile(file, Buffer.from([0xff, 0xfe, 0x61]));
  await assert.rejects(store.readFile(id, 'invalid.txt'), { status: 415 });
  assert.deepEqual(await fs.readFile(file), Buffer.from([0xff, 0xfe, 0x61]));
});

test('copy adds a name when an existing frontmatter lacks one', async t => {
  const { store, homeDir } = await setup(t);
  await write(path.join(homeDir, '.agents/skills/no-name/SKILL.md'), '---\ndescription: A description\n---\n\nInstructions');
  const item = (await store.overview()).skills[0];
  const copied = await store.copySkill({ id: item.id, name: 'named-copy', target: 'codex' });
  assert.match((await store.readFile(copied.id, 'SKILL.md')).content, /^---\nname: named-copy\n/);
});

test('external project instruction links are readonly while known personal originals remain writable', async t => {
  const { store, homeDir } = await setup(t);
  const outside = path.join(homeDir, 'documents/rules.md');
  await write(outside, '# External');
  const projectPath = path.join(homeDir, 'project');
  await fs.mkdir(projectPath);
  await fs.symlink(outside, path.join(projectPath, 'AGENTS.md'));
  await store.addProject({ path: projectPath });
  let overview = await store.overview();
  assert.equal(overview.instructions[0].writable, false);
  const item = overview.instructions[0];
  const current = await store.readFile(item.id, 'rules.md');
  await assert.rejects(store.saveFile({ id: item.id, file: 'rules.md', content: 'No', version: current.version }), { status: 403 });
  assert.equal(await fs.readFile(outside, 'utf8'), '# External');
  await write(path.join(homeDir, '.codex/AGENTS.md'), '# Approved global');
  await fs.unlink(path.join(projectPath, 'AGENTS.md'));
  await fs.symlink(path.join(homeDir, '.codex/AGENTS.md'), path.join(projectPath, 'AGENTS.md'));
  overview = await store.overview();
  assert.equal(overview.instructions[0].writable, true);
  assert.equal(overview.instructions[0].projectIds.length, 1);
});

test('restore refuses a changed parent symlink target', async t => {
  const { store, homeDir } = await setup(t);
  const { id } = await create(store);
  const archive = await store.retireSkill({ id });
  const skillRoot = path.join(homeDir, '.agents/skills');
  await fs.rmdir(skillRoot);
  const other = path.join(homeDir, 'other');
  await fs.mkdir(other);
  await fs.symlink(other, skillRoot);
  await assert.rejects(store.restoreSkill({ archiveId: archive.id }), { status: 409 });
  assert.equal((await store.overview()).archives.length, 1);
  assert.deepEqual(await fs.readdir(other), []);
});


test('project discovery reaches skills and instructions beyond eighteen folders', async t => {
  const { store, homeDir } = await setup(t);
  const projectPath = path.join(homeDir, 'deep-project');
  const nested = path.join(projectPath, ...Array.from({ length: 24 }, (_, i) => `level-${i}`));
  const skillPath = path.join(nested, '.agents/skills/deep-review/SKILL.md');
  await write(skillPath, fixture('deep-review'));
  await write(path.join(nested, 'AGENTS.md'), '# Deep instructions');
  await fs.symlink(projectPath, path.join(nested, '.agents/skills/cycle'));
  const project = await store.addProject({ path: projectPath });
  const overview = await store.overview();
  const skill = overview.skills.find(item => item.name === 'deep-review');
  assert.ok(skill);
  assert.equal(skill.projectId, project.id);
  assert.equal(skill.writable, true);
  assert.ok(overview.instructions.some(item => item.path === path.join(nested, 'AGENTS.md')));
  assert.deepEqual(overview.warnings, []);
  const current = await store.readFile(skill.id, 'SKILL.md');
  await store.saveFile({ id: skill.id, file: 'SKILL.md', version: current.version, content: current.content + '\nDeep edit.\n' });
  assert.match(await fs.readFile(skillPath, 'utf8'), /Deep edit/);
});

test('retirement rolls back original files and aliases when state persistence fails', async t => {
  const { store, homeDir, dataDir } = await setup(t);
  const { id } = await create(store);
  await fs.mkdir(path.join(dataDir, 'state.json'));
  await assert.rejects(store.retireSkill({ id }));
  const overview = await store.overview();
  assert.equal(overview.skills.length, 1);
  assert.equal(overview.archives.length, 0);
  assert.equal(overview.skills[0].locations.length, 2);
  assert.equal((await fs.lstat(path.join(homeDir, '.claude/skills/review-code'))).isSymbolicLink(), true);
  await fs.rmdir(path.join(dataDir, 'state.json'));
  assert.ok((await store.retireSkill({ id })).id);
});

test('restore rolls back to the archive when state persistence fails', async t => {
  const { store, homeDir, dataDir } = await setup(t);
  const { id } = await create(store);
  const archive = await store.retireSkill({ id });
  await fs.unlink(path.join(dataDir, 'state.json'));
  await fs.mkdir(path.join(dataDir, 'state.json'));
  await assert.rejects(store.restoreSkill({ archiveId: archive.id }));
  const overview = await store.overview();
  assert.equal(overview.skills.length, 0);
  assert.equal(overview.archives.length, 1);
  await assert.rejects(fs.lstat(path.join(homeDir, '.claude/skills/review-code')), { code: 'ENOENT' });
  await fs.rmdir(path.join(dataDir, 'state.json'));
  assert.deepEqual(await store.restoreSkill({ archiveId: archive.id }), { id });
});

test('copy removes installed files and aliases when provenance persistence fails', async t => {
  const { store, homeDir, dataDir } = await setup(t);
  const { id } = await create(store);
  await fs.mkdir(path.join(dataDir, 'state.json'));
  await assert.rejects(store.copySkill({ id, name: 'failed-copy', target: 'shared' }));
  for (const relative of ['.agents/skills/failed-copy', '.claude/skills/failed-copy']) {
    await assert.rejects(fs.lstat(path.join(homeDir, relative)), { code: 'ENOENT' });
  }
  assert.equal((await store.overview()).skills.length, 1);
  await fs.rmdir(path.join(dataDir, 'state.json'));
  const copied = await store.copySkill({ id, name: 'failed-copy', target: 'shared' });
  assert.equal((await store.detail(copied.id)).item.copiedFrom.name, 'review-code');
});

test('project discovery has no entry cutoff and recognizes skills outside client roots', async t => {
  const { store, homeDir } = await setup(t);
  const projectPath = path.join(homeDir, 'large-project');
  const noise = path.join(projectPath, 'a-documents');
  await fs.mkdir(noise, { recursive: true });
  for (let offset = 0; offset < 8100; offset += 100) {
    await Promise.all(Array.from({ length: 100 }, (_, index) =>
      fs.writeFile(path.join(noise, `document-${offset + index}.md`), Buffer.from([0]))
    ));
  }
  await write(path.join(projectPath, 'z-tools/.kiro/skills/review/SKILL.md'), fixture('kiro-review'));
  await write(path.join(projectPath, 'z-tools/custom-workflow/SKILL.md'), fixture('custom-review'));
  await write(path.join(projectPath, 'z-tools/AGENTS.md'), '# Instructions');
  await write(path.join(projectPath, 'node_modules/package/skills/skipped/SKILL.md'), fixture('dependency'));
  await store.addProject({ path: projectPath });
  const overview = await store.overview();
  assert.deepEqual(overview.skills.map(item => item.name).sort(), ['custom-review', 'kiro-review']);
  assert.equal(overview.instructions.length, 1);
  assert.deepEqual(overview.warnings, []);
});

test('nested skills folders follow directory aliases without cycles or writable external targets', async t => {
  const { store, homeDir } = await setup(t);
  const projectPath = path.join(homeDir, 'linked-project');
  const skills = path.join(projectPath, 'packages/tool/skills');
  const outside = path.join(homeDir, 'outside-review');
  await write(path.join(outside, 'SKILL.md'), fixture('external-review'));
  await write(path.join(skills, 'local/SKILL.md'), fixture('local-review'));
  await fs.symlink(outside, path.join(skills, 'external'));
  await fs.symlink(skills, path.join(skills, 'cycle'));
  await store.addProject({ path: projectPath });
  const overview = await store.overview();
  assert.equal(overview.skills.length, 2);
  const external = overview.skills.find(item => item.name === 'external-review');
  assert.equal(external.writable, false);
  assert.equal(overview.skills.find(item => item.name === 'local-review').writable, true);
  await assert.rejects(store.saveFile({ id: external.id, file: 'SKILL.md', content: 'No', version: '' }), { status: 403 });
});

test('known plugin contents include manifests and supporting files while external links and traversal stay blocked', async t => {
  const { store, homeDir } = await setup(t);
  const root = path.join(homeDir, '.codex/plugins/cache/provider/example/1');
  await write(path.join(root, 'skills/review/SKILL.md'), fixture('plugin-review'));
  await write(path.join(root, '.claude-plugin/plugin.json'), '{"name":"example"}');
  await write(path.join(root, 'commands/review.md'), '# Command');
  await write(path.join(root, '.openclaw/skills/nested/SKILL.md'), fixture('nested'));
  await write(path.join(root, 'alternate/SKILL.md'), fixture('alternate'));
  await write(path.join(homeDir, 'private.txt'), 'Outside plugin');
  await fs.symlink(path.join(homeDir, 'private.txt'), path.join(root, 'external.txt'));
  await fs.symlink(root, path.join(root, 'cycle'));
  const overview = await store.overview();
  const item = overview.skills.find(value => value.name === 'plugin-review');
  assert.ok(overview.skills.every(value => value.plugin?.id === item.plugin.id));
  assert.equal(item.plugin.name, 'example');
  assert.equal(item.plugin.path, root);
  const contents = await store.pluginFiles(item.id);
  assert.deepEqual(contents.files.map(file => file.path).sort(), ['.claude-plugin/plugin.json', '.openclaw/skills/nested/SKILL.md', 'alternate/SKILL.md', 'commands/review.md', 'skills/review/SKILL.md']);
  assert.equal((await store.readPluginFile(item.id, '.claude-plugin/plugin.json')).content, '{"name":"example"}');
  await assert.rejects(store.readPluginFile(item.id, '../private.txt'), { status: 400 });
  await assert.rejects(store.readPluginFile(item.id, 'external.txt'), { status: 403 });
  const personal = await create(store);
  await assert.rejects(store.pluginFiles(personal.id), { status: 403 });
});

test('app-provided origins use known canonical Codex providers and system sources without implying authorship', async t => {
  const { store, homeDir } = await setup(t);
  const providers = ['openai-bundled', 'openai-curated', 'openai-curated-remote', 'openai-primary-runtime'];
  for (const provider of providers)
    await write(path.join(homeDir, `.codex/plugins/cache/${provider}/sample/1/skills/review/SKILL.md`), fixture(provider));
  const appFolder = path.join(homeDir, '.codex/plugins/cache/openai-curated-remote/sample/1/skills/review');
  await fs.mkdir(path.join(homeDir, '.agents/skills'), { recursive: true });
  await fs.symlink(appFolder, path.join(homeDir, '.agents/skills/app-alias'));
  await write(path.join(homeDir, '.codex/skills/.system/helper/SKILL.md'), fixture('system-helper'));
  await write(path.join(homeDir, '.codex/skills/synced/review/SKILL.md'), fixture('synced-review'));
  await write(path.join(homeDir, '.codex/plugins/cache/openai-custom/sample/1/skills/review/SKILL.md'), fixture('custom-provider'));
  await write(path.join(homeDir, '.claude/plugins/cache/openai-curated-remote/sample/1/skills/review/SKILL.md'), fixture('other-client'));
  await create(store);
  const items = (await store.overview()).skills;
  for (const name of [...providers, 'system-helper']) {
    const item = items.find(value => value.name === name);
    assert.equal(item.appProvided, true);
    assert.equal(item.writable, false);
  }
  for (const name of ['synced-review', 'custom-provider', 'other-client', 'review-code'])
    assert.equal(items.find(value => value.name === name).appProvided, false);
  const app = items.find(value => value.name === 'openai-curated-remote');
  assert.equal(app.plugin.provider, 'openai-curated-remote');
  assert.equal(app.locations.length, 2);
  assert.equal(items.filter(item => item.appProvided).length, 5);
});
