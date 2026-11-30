import fs from 'node:fs/promises';
import path from 'node:path';
import { createHash, randomUUID } from 'node:crypto';

const MAX_TEXT = 2 * 1024 * 1024;
const MAX_FILES = 8000;
const ignored = new Set(['.git', 'node_modules', '.next', 'dist', 'build', '.venv', 'venv', '.cache', 'coverage']);
const instructionNames = new Set(['AGENTS.md', 'AGENTS.override.md', 'CLAUDE.md', 'CLAUDE.local.md']);
const digest = value => createHash('sha256').update(value).digest('hex');
const inside = (base, target) => target === base || target.startsWith(base + path.sep);
const identifier = value => digest(value).slice(0, 24);
const fail = (message, status = 400, code) => Object.assign(new Error(message), { status, code });
const exists = async file => { try { await fs.lstat(file); return true; } catch (error) { if (error.code === 'ENOENT') return false; throw error; } };
const jsonRead = async (file, fallback) => { try { return JSON.parse(await fs.readFile(file, 'utf8')); } catch (error) { if (error.code === 'ENOENT') return fallback; throw fail(`Could not read the data file: ${path.basename(file)}.`, 500); } };
const parseScalar = value => { const trimmed = value.trim(); if (trimmed.startsWith('"')) { try { return JSON.parse(trimmed); } catch {} } return trimmed.replace(/^'(.*)'$/, '$1').replace(/''/g, "'"); };

function frontmatter(content, fallback) {
  const match = content.match(/^---\s*\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/);
  const result = { name: fallback, description: '' };
  if (!match) return result;
  const lines = match[1].split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    const field = lines[index].match(/^(name|description):\s*(.*)$/);
    if (!field) continue;
    let value = field[2];
    if (/^[>|][-+]?\s*$/.test(value)) {
      const parts = [];
      while (index + 1 < lines.length && /^(\s+|$)/.test(lines[index + 1])) parts.push(lines[++index].trim());
      value = parts.join(field[2].startsWith('>') ? ' ' : '\n');
    } else value = parseScalar(value);
    if (value) result[field[1]] = value;
  }
  return result;
}

async function readText(file) {
  const stat = await fs.stat(file);
  if (!stat.isFile() || stat.size > MAX_TEXT) throw fail('The file is not editable text or exceeds 2 MB.', 413);
  const buffer = await fs.readFile(file);
  if (buffer.includes(0)) throw fail('This binary file cannot be edited as text.', 415);
  try { return new TextDecoder('utf-8', { fatal: true }).decode(buffer); } catch { throw fail('The file does not contain valid UTF-8 text.', 415); }
}

async function atomicWrite(file, content, mode = 0o600) {
  await fs.mkdir(path.dirname(file), { recursive: true });
  const temporary = path.join(path.dirname(file), `.skill-visualizer-${randomUUID()}.tmp`);
  try {
    await fs.writeFile(temporary, content, { flag: 'wx', mode });
    await fs.rename(temporary, file);
  } finally { await fs.rm(temporary, { force: true }); }
}

export async function createStore({ homeDir, dataDir }) {
  homeDir = await fs.realpath(path.resolve(homeDir));
  dataDir = path.resolve(dataDir);
  await fs.mkdir(dataDir, { recursive: true, mode: 0o700 });
  dataDir = await fs.realpath(dataDir);
  const stateFile = path.join(dataDir, 'state.json');
  const state = await jsonRead(stateFile, { projects: [], metadata: {}, archives: [] });
  if (!Array.isArray(state.projects) || !state.metadata || !Array.isArray(state.archives)) throw fail('The local data format is invalid.', 500);
  let index = new Map();
  let writeQueue = Promise.resolve();
  const serial = operation => (...args) => { const result = writeQueue.then(() => operation(...args)); writeQueue = result.catch(() => {}); return result; };
  const persist = () => atomicWrite(stateFile, JSON.stringify(state, null, 2));
  const roots = [
    { path: path.join(homeDir, '.agents/skills'), source: 'Shared', scope: 'personal', writable: true },
    { path: path.join(homeDir, '.codex/skills'), source: 'Codex', scope: 'personal', writable: true },
    { path: path.join(homeDir, '.claude/skills'), source: 'Claude', scope: 'personal', writable: true },
    { path: path.join(homeDir, '.codex/plugins/cache'), source: 'Codex plugin · cache', scope: 'plugin', writable: false },
    { path: path.join(homeDir, '.claude/plugins/cache'), source: 'Claude plugin · cache', scope: 'plugin', writable: false }
  ];

  async function scan() {
    const found = new Map();
    const warnings = [];
    let visited = 0;
    let bounded = false;
    async function add(file, source, kind) {
      try {
        if (kind === 'skill' && (await fs.lstat(file)).isSymbolicLink()) {
          warnings.push(`Skipped an individually linked SKILL.md; link the entire folder to preserve its boundaries: ${file}`);
          return;
        }
        const real = await fs.realpath(file);
        if (!inside(homeDir, real) && source.scope !== 'project') {
          warnings.push(`Skipped a link outside your home folder: ${file}`);
          return;
        }
        const content = await readText(real);
        const id = identifier(real);
        const isManaged = /(?:^|\/)\.system(?:\/|$)|(?:^|\/)synced(?:\/|$)|\/\.(?:codex|claude)\/plugins\//.test(real) || /(?:^|\/)\.system(?:\/|$)|(?:^|\/)synced(?:\/|$)/.test(file);
        const sharedOriginal = found.get(id);
        const outsideProject = source.scope === 'project' && !inside(source.root, real) && !(sharedOriginal && ['personal', 'global'].includes(sharedOriginal.scope));
        if (outsideProject) warnings.push(`Read-only external link: ${file}`);
        const writable = source.writable && !isManaged && !outsideProject;
        if (found.has(id)) {
          const item = found.get(id);
          if (!item.locations.includes(file)) item.locations.push(file);
          if (source.projectId) item.projectIds = [...new Set([...(item.projectIds || []), source.projectId])];
          if (!writable) { item.writable = false; if (source.scope === 'plugin' || isManaged) item.scope = source.scope === 'plugin' ? 'plugin' : 'system'; }
          return;
        }
        const item = { id, name: path.basename(real), path: real, source: source.source, scope: isManaged && source.scope !== 'plugin' ? 'system' : source.scope, projectId: source.projectId, projectIds: source.projectId ? [source.projectId] : [], writable, locations: [file], kind };
        if (kind === 'skill') Object.assign(item, frontmatter(content, path.basename(path.dirname(real))), { content, hash: digest(content), category: '', tags: [], favorite: false }, state.metadata[id] || {});
        else { item.client = /CLAUDE/.test(path.basename(file)) ? 'claude' : 'codex'; item.imports = [...content.matchAll(/(?:^|\s)@([^\s`]+\.md)/gm)].map(match => match[1]); }
        found.set(id, item);
      } catch (error) { if (error.code !== 'ENOENT') warnings.push(`Could not read ${file}: ${error.message}`); }
    }
    async function walk(directory, source, mode, ancestors = new Set(), depth = 0) {
      if (depth > 18 || visited >= MAX_FILES) { bounded = true; return; }
      let real;
      try { real = await fs.realpath(directory); } catch (error) { if (error.code !== 'ENOENT') warnings.push(`Could not scan ${directory}.`); return; }
      if (ancestors.has(real) || inside(dataDir, real)) return;
      const chain = new Set([...ancestors, real]);
      let entries;
      try { entries = await fs.readdir(directory, { withFileTypes: true }); } catch { warnings.push(`Could not scan ${directory}.`); return; }
      entries.sort((a, b) => a.name.localeCompare(b.name));
      for (const entry of entries) {
        if (++visited > MAX_FILES) { bounded = true; break; }
        if (ignored.has(entry.name)) continue;
        const target = path.join(directory, entry.name);
        if ((mode === 'skills' || /\/(?:\.agents|\.codex|\.claude)\/skills\//.test(target)) && entry.name === 'SKILL.md') await add(target, source, 'skill');
        if (mode === 'instructions' && instructionNames.has(entry.name)) await add(target, source, 'instruction');
        if (entry.isDirectory()) await walk(target, source, mode, chain, depth + 1);
        else if (entry.isSymbolicLink() && mode === 'skills') {
          try { if ((await fs.stat(target)).isDirectory()) await walk(target, source, mode, chain, depth + 1); } catch {}
        }
      }
    }
    for (const root of roots) { visited = 0; await walk(root.path, root, 'skills'); }
    for (const filename of ['.codex/AGENTS.md', '.codex/AGENTS.override.md', '.claude/CLAUDE.md']) await add(path.join(homeDir, filename), { source: 'Global', scope: 'global', writable: true }, 'instruction');
    for (const project of state.projects) {
      const source = { scope: 'project', source: project.name, projectId: project.id, root: project.path, writable: true };
      for (const relative of ['.agents/skills', '.codex/skills', '.claude/skills']) { visited = 0; await walk(path.join(project.path, relative), source, 'skills'); }
      visited = 0;
      await walk(project.path, source, 'instructions');
    }
    if (bounded) warnings.push('The scan reached its limit. Some deep or large folders are not shown.');
    index = found;
    return { skills: [...found.values()].filter(item => item.kind === 'skill').sort((a, b) => a.name.localeCompare(b.name)), instructions: [...found.values()].filter(item => item.kind === 'instruction').sort((a, b) => a.path.localeCompare(b.path)), projects: state.projects, archives: state.archives.map(({ directory, aliases, ...archive }) => archive), warnings: [...new Set(warnings)] };
  }

  async function getItem(id, writable = false) {
    if (typeof id !== 'string') throw fail('Invalid identifier.');
    await scan();
    const item = index.get(id);
    if (!item) throw fail('The file is no longer available. Refresh the library.', 404);
    if (writable && !item.writable) throw fail('This source is read-only. Create a personal copy.', 403);
    return item;
  }

  async function resolveFile(item, relative) {
    if (typeof relative !== 'string' || !relative || relative.includes('\0') || path.isAbsolute(relative) || relative.split(/[\\/]/).includes('..')) throw fail('Invalid file path.', 400);
    if (item.kind === 'instruction' && relative !== path.basename(item.path) && !item.locations.some(location => path.basename(location) === relative)) throw fail('The file does not belong to these instructions.', 403);
    const base = path.dirname(item.path);
    const candidate = item.kind === 'instruction' ? item.path : path.resolve(base, relative);
    if (!inside(base, candidate)) throw fail('The file is outside the skill folder.', 403);
    const real = await fs.realpath(candidate).catch(error => { if (error.code === 'ENOENT') throw fail('File not found.', 404); throw error; });
    if (!inside(base, real)) throw fail('Links to external files cannot be edited.', 403);
    if (item.kind === 'instruction' && real !== item.path) throw fail('The file target changed. Refresh the library.', 409);
    return real;
  }

  async function readFile(id, file) {
    const item = await getItem(id);
    const real = await resolveFile(item, file);
    const content = await readText(real);
    return { content, version: digest(content), path: real };
  }

  async function fileList(item) {
    if (item.kind === 'instruction') return [{ path: path.basename(item.path), size: (await fs.stat(item.path)).size }];
    const base = path.dirname(item.path);
    const output = [];
    const seen = new Set();
    async function visit(folder, depth = 0) {
      if (depth > 12 || output.length > 1500) return;
      for (const entry of await fs.readdir(folder, { withFileTypes: true })) {
        if (ignored.has(entry.name) || entry.name.startsWith('.skill-visualizer-')) continue;
        const file = path.join(folder, entry.name);
        const real = await fs.realpath(file).catch(() => null);
        if (!real || !inside(base, real) || seen.has(real)) continue;
        seen.add(real);
        const stat = await fs.stat(real);
        if (stat.isDirectory()) await visit(file, depth + 1);
        else if (stat.isFile()) output.push({ path: path.relative(base, file), size: stat.size });
      }
    }
    await visit(base);
    return output.sort((a, b) => a.path === 'SKILL.md' ? -1 : b.path === 'SKILL.md' ? 1 : a.path.localeCompare(b.path));
  }

  const tokens = value => new Set(value.toLocaleLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').match(/[\p{L}\p{N}]{3,}/gu) || []);
  function similarities(item) {
    if (item.kind !== 'skill') return [];
    const a = tokens(`${item.name} ${item.description} ${item.content.slice(0, 6000)}`);
    return [...index.values()].filter(other => other.kind === 'skill' && other.id !== item.id).map(other => {
      if (other.hash === item.hash) return { id: other.id, name: other.name, reason: 'Identical SKILL.md content; also review the supporting files.', score: 1 };
      const b = tokens(`${other.name} ${other.description} ${other.content.slice(0, 6000)}`);
      const overlap = [...a].filter(token => b.has(token)).length;
      const score = overlap / Math.max(1, new Set([...a, ...b]).size);
      return { id: other.id, name: other.name, reason: other.name === item.name ? 'Same name, different content.' : 'Matching words in the name, description, and instructions.', score: other.name === item.name ? Math.max(0.7, score) : score };
    }).filter(other => other.score >= 0.2).sort((a, b) => b.score - a.score).slice(0, 10);
  }

  async function detail(id) { const item = await getItem(id); return { item, files: await fileList(item), similarities: similarities(item) }; }
  const historyPath = (id, file) => path.join(dataDir, 'history', identifier(id + '\0' + file) + '.json');
  async function history(id, file) {
    const item = await getItem(id);
    await resolveFile(item, file);
    return { revisions: await jsonRead(historyPath(id, file), []) };
  }

  async function saveFile({ id, file, content, version }) {
    if (typeof content !== 'string' || Buffer.byteLength(content) > MAX_TEXT || content.includes('\0')) throw fail('Content is invalid or too large.', 400);
    const item = await getItem(id, true);
    const target = await resolveFile(item, file);
    const currentContent = await readText(target);
    const current = { content: currentContent, version: digest(currentContent), path: target };
    if (version !== current.version) throw Object.assign(fail('The file changed outside this window. Review the current version before saving.', 409, 'CONFLICT'), { current });
    if (content === currentContent) return current;
    const revisions = await jsonRead(historyPath(id, file), []);
    revisions.unshift({ id: randomUUID(), createdAt: new Date().toISOString(), content: currentContent });
    await atomicWrite(historyPath(id, file), JSON.stringify(revisions.slice(0, 100)));
    if (await resolveFile(item, file) !== target || digest(await readText(target)) !== version) throw fail('The file changed while saving. Reload it.', 409, 'CONFLICT');
    await atomicWrite(target, content, (await fs.stat(target)).mode & 0o777);
    return { content, version: digest(content), path: target };
  }

  async function metadata({ id, category, tags, favorite }) {
    await getItem(id);
    const previous = state.metadata[id] || {};
    if (category !== undefined && (typeof category !== 'string' || category.length > 100)) throw fail('Invalid category.');
    if (tags !== undefined && (!Array.isArray(tags) || tags.length > 30 || tags.some(tag => typeof tag !== 'string' || tag.length > 80))) throw fail('Invalid tags.');
    if (favorite !== undefined && typeof favorite !== 'boolean') throw fail('Invalid favorite value.');
    state.metadata[id] = { ...previous, category: category ?? previous.category ?? '', tags: tags === undefined ? previous.tags || [] : [...new Set(tags.map(tag => tag.trim()).filter(Boolean))], favorite: favorite ?? previous.favorite ?? false };
    await persist();
    return { ok: true };
  }

  function skillLocation(name, target) {
    if (typeof name !== 'string' || !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name) || name.length > 64) throw fail('Use a name of up to 64 characters with lowercase letters, numbers, and hyphens.');
    if (!['shared', 'codex', 'claude'].includes(target)) throw fail('Invalid destination.');
    const root = path.join(homeDir, target === 'shared' ? '.agents/skills' : target === 'codex' ? '.codex/skills' : '.claude/skills');
    return { directory: path.join(root, name), alias: target === 'shared' ? path.join(homeDir, '.claude/skills', name) : null };
  }

  async function prepareLocation(name, target) {
    const location = skillLocation(name, target);
    for (const value of [location.directory, location.alias].filter(Boolean)) if (await exists(value)) throw fail('A skill or link with that name already exists at the destination.', 409);
    for (const value of [location.directory, location.alias].filter(Boolean)) {
      await fs.mkdir(path.dirname(value), { recursive: true });
      if (!inside(homeDir, await fs.realpath(path.dirname(value)))) throw fail('The destination points outside your home folder.', 403);
    }
    return location;
  }

  async function installSkill(name, target, write) {
    const location = await prepareLocation(name, target);
    await fs.mkdir(location.directory);
    let aliasCreated = false;
    try {
      await write(location.directory);
      if (location.alias) { await fs.symlink(location.directory, location.alias, 'dir'); aliasCreated = true; }
      return { id: identifier(await fs.realpath(path.join(location.directory, 'SKILL.md'))) };
    } catch (error) {
      if (aliasCreated) await fs.unlink(location.alias);
      await fs.rm(location.directory, { recursive: true, force: true });
      throw error;
    }
  }

  async function createSkill({ name, description, body, target = 'shared' }) {
    if (typeof description !== 'string' || !description.trim() || description.length > 4000 || typeof body !== 'string' || !body.trim() || Buffer.byteLength(body) > MAX_TEXT - 5000) throw fail('Add a description and instructions for the skill.');
    return installSkill(name, target, directory => fs.writeFile(path.join(directory, 'SKILL.md'), `---\nname: ${name}\ndescription: ${JSON.stringify(description.trim())}\n---\n\n${body.trim()}\n`, { flag: 'wx', mode: 0o600 }));
  }

  async function copySkill({ id, name, target = 'shared' }) {
    const item = await getItem(id);
    if (item.kind !== 'skill') throw fail('Only skills can be copied.');
    const base = path.dirname(item.path);
    let count = 0;
    let bytes = 0;
    async function copy(source, destination, chain = new Set()) {
      const real = await fs.realpath(source);
      if (!inside(base, real)) throw fail('The skill links to external resources. It was not copied.', 403);
      if (chain.has(real)) throw fail('The skill contains a link cycle.');
      const stat = await fs.stat(real);
      if (++count > 1500 || (bytes += stat.isFile() ? stat.size : 0) > 40 * 1024 * 1024) throw fail('The skill exceeds the copy limit of 40 MB or 1500 files.', 413);
      if (stat.isDirectory()) {
        await fs.mkdir(destination, { recursive: true });
        for (const entry of await fs.readdir(real)) if (!ignored.has(entry)) await copy(path.join(real, entry), path.join(destination, entry), new Set([...chain, real]));
      } else if (stat.isFile()) { await fs.copyFile(real, destination, fs.constants.COPYFILE_EXCL); await fs.chmod(destination, stat.mode & 0o777); }
      else throw fail('The skill contains a resource that cannot be copied.');
    }
    return installSkill(name, target, async directory => {
      for (const entry of await fs.readdir(base)) if (!ignored.has(entry)) await copy(path.join(base, entry), path.join(directory, entry));
      const main = path.join(directory, 'SKILL.md');
      const content = await readText(main);
      const front = content.match(/^---\s*\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/);
      const updated = front ? content.replace(front[0], `---\n${/^name:/m.test(front[1]) ? front[1].replace(/^name:.*$/m, `name: ${name}`) : `name: ${name}\n${front[1]}`}\n---\n`) : `---\nname: ${name}\ndescription: ${JSON.stringify(item.description || 'Personal copy')}\n---\n\n${content}`;
      await fs.writeFile(main, updated);
      const newId = identifier(await fs.realpath(main));
      state.metadata[newId] = { copiedFrom: { name: item.name, path: item.path, source: item.source, copiedAt: new Date().toISOString() } };
      try { await persist(); } catch (error) { delete state.metadata[newId]; throw error; }
    });
  }

  async function retireSkill({ id }) {
    const item = await getItem(id, true);
    if (item.kind !== 'skill' || item.scope !== 'personal') throw fail('Only personal skills can be retired.', 403);
    const original = path.dirname(item.path);
    if (roots.some(root => root.path === original) || roots.some(root => inside(original, root.path))) throw fail('A folder containing an entire library cannot be retired.', 403);
    if ([...index.values()].some(other => other.id !== id && inside(original, other.path))) throw fail('This folder contains other skills. Retire them separately first.', 409);
    const aliases = [];
    for (const location of item.locations) {
      if (location === item.path) continue;
      const folder = path.dirname(location);
      if ((await fs.lstat(folder)).isSymbolicLink()) aliases.push({ path: folder, target: await fs.readlink(folder), parentReal: await fs.realpath(path.dirname(folder)), type: 'dir' });
      else if ((await fs.lstat(location)).isSymbolicLink()) aliases.push({ path: location, target: await fs.readlink(location), parentReal: await fs.realpath(path.dirname(location)), type: 'file' });
      else throw fail('Could not determine how to restore a shared location.', 409);
    }
    const archiveId = randomUUID();
    const directory = path.join(dataDir, 'retired', archiveId);
    await fs.mkdir(path.dirname(directory), { recursive: true });
    const archive = { id: archiveId, skillId: id, name: item.name, originalPath: original, originalParent: await fs.realpath(path.dirname(original)), retiredAt: new Date().toISOString(), locations: item.locations, directory, aliases };
    await fs.rename(original, directory).catch(error => { if (error.code === 'EXDEV') throw fail('The file is on another volume. The skill was not retired.', 409); throw error; });
    const removed = [];
    try {
      for (const alias of aliases) { await fs.unlink(alias.path); removed.push(alias); }
      state.archives.push(archive);
      await persist();
    } catch (error) {
      state.archives = state.archives.filter(value => value.id !== archiveId);
      await fs.rename(directory, original);
      for (const alias of removed) await fs.symlink(alias.target, alias.path, alias.type);
      throw error;
    }
    return { id: archiveId };
  }

  async function restoreSkill({ archiveId }) {
    const archive = state.archives.find(value => value.id === archiveId);
    if (!archive) throw fail('The retired skill was not found.', 404);
    for (const destination of [archive.originalPath, ...archive.aliases.map(alias => alias.path)]) if (await exists(destination)) throw fail('An original location is occupied. The skill was not restored.', 409);
    await fs.mkdir(path.dirname(archive.originalPath), { recursive: true });
    if (await fs.realpath(path.dirname(archive.originalPath)) !== archive.originalParent) throw fail('The original folder target changed. The skill was not restored.', 409);
    for (const alias of archive.aliases) {
      await fs.mkdir(path.dirname(alias.path), { recursive: true });
      if (await fs.realpath(path.dirname(alias.path)) !== alias.parentReal) throw fail('A shared folder target changed. The skill was not restored.', 409);
    }
    await fs.rename(archive.directory, archive.originalPath);
    const created = [];
    try {
      for (const alias of archive.aliases) { await fs.mkdir(path.dirname(alias.path), { recursive: true }); await fs.symlink(alias.target, alias.path, alias.type); created.push(alias); }
      state.archives = state.archives.filter(value => value.id !== archiveId);
      await persist();
    } catch (error) {
      if (!state.archives.some(value => value.id === archiveId)) state.archives.push(archive);
      for (const alias of created) await fs.unlink(alias.path);
      await fs.rename(archive.originalPath, archive.directory);
      throw error;
    }
    return { id: archive.skillId };
  }

  async function addProject({ path: input }) {
    if (typeof input !== 'string' || !input.trim()) throw fail('Enter the project folder.');
    const expanded = input === '~' ? homeDir : input.startsWith('~/') ? path.join(homeDir, input.slice(2)) : input;
    if (!path.isAbsolute(expanded)) throw fail('Use an absolute path for the project.');
    const real = await fs.realpath(expanded).catch(() => { throw fail('The project folder does not exist.', 404); });
    if (!(await fs.stat(real)).isDirectory()) throw fail('The project must be a folder.');
    if (real === homeDir || real === path.parse(real).root || inside(dataDir, real)) throw fail('Select a specific project rather than the home or data folder.');
    const existing = state.projects.find(project => project.path === real);
    if (existing) return existing;
    const project = { id: identifier(real), name: path.basename(real), path: real };
    state.projects.push(project);
    await persist();
    return project;
  }

  async function createInstruction({ scope, client, projectId, directory = '', content }) {
    if (!['global', 'project'].includes(scope) || !['codex', 'claude'].includes(client)) throw fail('Invalid scope or client.');
    if (typeof content !== 'string' || !content.trim() || Buffer.byteLength(content) > MAX_TEXT || content.includes('\0')) throw fail('Add valid instructions.');
    let base;
    let destination;
    if (scope === 'global') {
      base = path.join(homeDir, client === 'codex' ? '.codex' : '.claude');
      destination = path.join(base, client === 'codex' ? 'AGENTS.md' : 'CLAUDE.md');
    } else {
      const project = state.projects.find(value => value.id === projectId);
      if (!project) throw fail('Select a project.', 404);
      if (typeof directory !== 'string' || path.isAbsolute(directory) || directory.split(/[\\/]/).includes('..') || directory.includes('\0')) throw fail('The subfolder must be inside the project.');
      base = project.path;
      const folder = path.resolve(base, directory);
      if (!inside(base, folder)) throw fail('The subfolder is outside the project.', 403);
      const realFolder = await fs.realpath(folder).catch(() => { throw fail('The subfolder does not exist yet.', 404); });
      if (!inside(base, realFolder)) throw fail('The subfolder links outside the project.', 403);
      destination = path.join(realFolder, client === 'codex' ? 'AGENTS.md' : 'CLAUDE.md');
    }
    await fs.mkdir(path.dirname(destination), { recursive: true });
    if (scope === 'global' && !inside(homeDir, await fs.realpath(path.dirname(destination)))) throw fail('The global destination is outside your home folder.', 403);
    if (await exists(destination)) throw fail('An instruction file already exists at that location.', 409);
    await fs.writeFile(destination, content, { flag: 'wx', mode: 0o600 });
    return { id: identifier(await fs.realpath(destination)) };
  }

  async function restoreFile({ id, file, revision, version }) {
    const revisions = (await history(id, file)).revisions;
    const previous = revisions.find(value => value.id === revision);
    if (!previous) throw fail('The revision is no longer available.', 404);
    return saveFile({ id, file, content: previous.content, version });
  }

  return { overview: scan, detail, readFile, history, saveFile: serial(saveFile), metadata: serial(metadata), createSkill: serial(createSkill), copySkill: serial(copySkill), retireSkill: serial(retireSkill), restoreSkill: serial(restoreSkill), restoreFile: serial(restoreFile), addProject: serial(addProject), createInstruction: serial(createInstruction) };
}
