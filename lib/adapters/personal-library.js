import fs from 'node:fs/promises';
import path from 'node:path';
import { fail } from '../domain/skills.js';
import { clients, manifestName, skillFolder, validateManifest } from '../domain/personal-library.js';
import { digest, identifier, inside, readText } from './filesystem.js';
import { changed, createLibraryTransactions, entry, physicalDirectory, sameEntry } from './library-transactions.js';

const conflict = (message) => fail(message, 409, 'LIBRARY_CONFLICT');
const overlapping = (a, b) => inside(a, b) || inside(b, a);

export function createPersonalLibrary({ homeDir, dataDir, workspace, checkpoint }) {
  const transactions = createLibraryTransactions(dataDir, checkpoint, tree);
  const endpoints = Object.fromEntries(clients.map((client) => [client, path.join(homeDir, `.${client}/skills`)]));
  const nativeRoots = [path.join(homeDir, '.agents/skills'), ...Object.values(endpoints)];
  const reserved = [dataDir, ...['agents', ...clients].map((name) => path.join(homeDir, '.' + name)),
    '/etc', '/private/etc', '/System', '/Library', '/usr', '/dev', '/proc', '/sys'];
  const reservedSegment = (folder) => folder.split(path.sep).some((part) => ['.system', 'synced'].includes(part.toLowerCase()));
  const reservedRoot = (folder) => reserved.some((directory) => overlapping(directory.toLowerCase(), folder.toLowerCase()));
  const libraryFolderAllowed = (folder) => folder !== path.parse(folder).root && folder !== homeDir &&
    !inside(folder, homeDir) && !reservedSegment(folder) && !reservedRoot(folder);

  async function observe(directory) {
    const root = path.parse(directory).root;
    let existing = root;
    let parent = await entry(root);
    const missing = [];
    for (const part of path.relative(root, directory).split(path.sep).filter(Boolean)) {
      const next = path.join(missing.at(-1) ?? existing, part);
      if (missing.length) {
        missing.push(next);
        continue;
      }
      const info = await entry(next);
      if (!info) missing.push(next);
      else {
        if (info.type !== 'directory' || await fs.realpath(next) !== next)
          throw conflict(`Choose a physical folder without symbolic links: ${next}`);
        existing = next;
        parent = info;
      }
    }
    return { directory, existing, parent, missing };
  }

  function directorySteps(observed) {
    return observed.missing.map((file, index) => ({
      kind: 'mkdir', file, ...(index === 0 ? { parent: observed.parent } : {})
    }));
  }

  function inputPath(input) {
    if (typeof input !== 'string' || !input.trim() || input.includes('\0') ||
      input.split('/').includes('..')) throw fail('Enter an absolute library folder or a path beginning with ~/.');
    const value = input.trim();
    let root = value.startsWith('~/') ? path.resolve(homeDir, value.slice(2)) : path.resolve(value);
    if (!value.startsWith('~/') && !path.isAbsolute(value)) throw fail('Enter an absolute library folder or a path beginning with ~/.');
    if (process.platform === 'darwin' && /^\/(tmp|var)(\/|$)/.test(root)) root = '/private' + root;
    if (!libraryFolderAllowed(root))
      throw fail('Choose a library folder separate from your home, app data, and client or system folders.');
    return root;
  }

  async function browseFolders(input) {
    const canBrowse = (folder) => inside(homeDir, folder) && !reservedSegment(folder) &&
      !reserved.some((directory) => inside(directory.toLowerCase(), folder.toLowerCase()));
    if (input !== undefined && (typeof input !== 'string' || !path.isAbsolute(input) || input.includes('\0')))
      throw fail('Choose a folder inside your home directory.');
    const folder = input === undefined ? homeDir : path.resolve(input);
    if (!canBrowse(folder)) throw fail('Choose a folder inside your home directory.', 403);
    const location = await observe(folder);
    if (location.missing.length) throw fail('The folder no longer exists.', 404);
    await physicalDirectory(folder, location.parent);
    const entries = await fs.readdir(folder, { withFileTypes: true }).catch((error) => {
      if (['EACCES', 'EPERM'].includes(error.code)) throw fail('The app cannot read this folder.', 403);
      throw error;
    });
    await physicalDirectory(folder, location.parent);
    const folders = entries.filter((item) => item.isDirectory())
      .map(({ name }) => ({ name, path: path.join(folder, name) }))
      .filter((item) => canBrowse(item.path)).sort((a, b) => a.name.localeCompare(b.name, 'en'));
    return { path: folder, parent: folder === homeDir ? null : path.dirname(folder), selectable: libraryFolderAllowed(folder), folders };
  }

  async function inspectRoot(input) {
    const root = inputPath(input);
    const location = await observe(root);
    const skills = await observe(path.join(root, 'skills'));
    const manifest = path.join(root, manifestName);
    const stat = location.missing.length ? null : await entry(manifest);
    let raw = null;
    let value = null;
    if (stat) {
      if (stat.type !== 'file') throw conflict('The manifest must be a physical file.');
      await physicalDirectory(root, location.parent);
      const file = await fs.open(manifest, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW);
      try {
        raw = new TextDecoder('utf-8', { fatal: true }).decode(await file.readFile());
      } catch {
        throw conflict('The manifest must contain valid UTF-8.');
      } finally {
        await file.close();
      }
      const current = await entry(manifest);
      if (!sameEntry(stat, current) || current?.stamp !== stat.stamp) throw changed();
      await physicalDirectory(root, location.parent);
      try {
        value = JSON.parse(raw);
      } catch {
        throw conflict('The library manifest is not valid JSON.');
      }
      value = validateManifest(value);
    }
    return { root, location, skills, manifest, stat, raw, value, hash: raw === null ? null : digest(raw) };
  }

  async function directSkill(folder) {
    const info = await entry(folder);
    if (info?.type !== 'directory' || await fs.realpath(folder) !== folder) return null;
    const main = path.join(folder, 'SKILL.md');
    const mainInfo = await entry(main);
    if (mainInfo?.type !== 'file') return null;
    return { folder, main, info, mainInfo };
  }

  async function inventory(root) {
    if (root.skills.missing.length) return [];
    const registered = new Map((root.value?.skills || []).map((skill) => [skill.path.slice(7), skill]));
    const names = new Set([...registered.keys(), ...await libraryNames(root)]);
    const listed = [];
    for (const name of [...names].filter(skillFolder).sort((a, b) => a.localeCompare(b))) {
      const folder = path.join(root.skills.directory, name);
      const skill = registered.get(name);
      const physical = await directSkill(folder);
      if (!physical && !skill) continue;
      listed.push({
        id: skill?.id ?? identifier(`pending\0${root.value?.id}\0${name}`),
        name, relative: `skills/${name}`, folder, ...(physical ?? {}),
        selection: skill?.selection ?? null,
        status: !physical ? 'missing' : skill ? 'registered' : 'pending'
      });
    }
    return listed;
  }

  async function libraryNames(root) {
    await physicalDirectory(root.skills.directory, root.skills.parent);
    return fs.readdir(root.skills.directory);
  }

  async function active(device, strict = true) {
    if (!device?.active) return null;
    try {
      const root = await inspectRoot(device.active.root);
      if (root.value?.id !== device.active.id || !sameEntry(root.location.parent, device.active.identity))
        throw conflict('The active library folder or its manifest changed. Open the library again in Settings.');
      if (root.skills.missing.length) throw conflict('The active library has no skills folder.');
      return root;
    } catch (error) {
      if (strict) throw error;
      return { root: device.active.root, error: error.message };
    }
  }

  async function scanContext(device) {
    const root = await active(device, false);
    const catalog = root?.value ? await inventory(root) : [];
    const libraries = Object.values(device?.libraries ?? {}).map(({ root }) => path.join(root, 'skills'));
    return {
      root: root?.value ? root.skills.directory : null,
      entries: new Map(catalog.filter((item) => item.main).map((item) => [item.main, item])),
      reservedIds: new Set([
        ...(root?.value?.skills ?? []).map(({ id }) => id),
        ...catalog.map(({ id }) => id),
        ...Object.keys(device?.adoptedIds ?? {})
      ]),
      oldRoots: libraries,
      configured: !!device?.active,
      warning: root?.error
    };
  }

  async function clientRoot(client) {
    const detected = (await entry(path.dirname(endpoints[client])))?.type === 'directory';
    try {
      return { ...await observe(endpoints[client]), safe: true, detected };
    } catch (error) {
      return { directory: endpoints[client], safe: false, detected, error: error.message };
    }
  }

  async function clientInventory(profile) {
    if (!profile.safe || profile.missing.length) return [];
    const list = [];
    await physicalDirectory(profile.directory, profile.parent);
    for (const name of await fs.readdir(profile.directory)) {
      if (!skillFolder(name)) continue;
      const file = path.join(profile.directory, name);
      const found = await entry(file);
      if (found?.type === 'link' || await directSkill(file))
        list.push({ name, path: file, kind: found.type === 'link' ? 'link' : 'native' });
    }
    return list.sort((a, b) => a.name.localeCompare(b.name));
  }

  async function link(profile, registered, ownership) {
    const file = path.join(profile.directory, registered.name);
    if (!profile.safe) return { file, status: 'unsafe', message: profile.error };
    const found = profile.missing.length ? null : await entry(file);
    const owned = found?.type === 'link' && ownership &&
      sameEntry(found, ownership.link) && sameEntry(profile.parent, ownership.parent);
    if (!found) return { file, found, status: 'missing' };
    if (owned) return { file, found, status: found.target === registered.folder ? 'owned' : 'owned-stale', owned: true, target: found.target };
    const actual = found.type === 'link' ? await fs.realpath(file).catch(() => null) : null;
    return {
      file, found, target: found.target,
      status: actual === registered.folder ? 'foreign-matching' : 'conflict'
    };
  }

  async function tree(folder) {
    const initial = await physicalDirectory(folder);
    const stack = [folder];
    const facts = [];
    let nested = false;
    while (stack.length) {
      const directory = stack.pop();
      for (const name of (await fs.readdir(directory)).sort()) {
        const file = path.join(directory, name);
        const item = await entry(file);
        if (!item) throw changed();
        if (item.device !== initial.device)
          throw conflict(`This folder crosses a filesystem boundary: ${file}`);
        if (name === 'SKILL.md' && directory !== folder) nested = true;
        if (item.type === 'directory') stack.push(file);
        else if (item.type === 'link') {
          const target = await fs.realpath(file).catch(() => null);
          if (path.isAbsolute(item.target) || !inside(folder, path.resolve(directory, item.target)) ||
            !target || !inside(folder, target))
            throw conflict(`This folder has a link that cannot move safely: ${file}`);
        } else if (item.type !== 'file') {
          throw conflict(`This folder contains an unsupported file: ${file}`);
        }
        facts.push([path.relative(folder, file), item.type, item.identity, item.stamp, item.target]);
      }
    }
    return { source: initial, version: digest(JSON.stringify(facts)), nested };
  }

  async function adoption(item) {
    const folder = path.dirname(item.path);
    if (item.scope !== 'personal' || item.library?.status !== 'native' || !nativeRoots.includes(path.dirname(folder)) ||
      !skillFolder(path.basename(folder)) || !await directSkill(folder))
      throw fail('Choose a physical personal skill in a known skill folder.', 403);
    const contents = await tree(folder);
    if (contents.nested) throw conflict('The folder contains another skill. Move nested skills separately.');
    const aliases = [];
    for (const location of item.locations) {
      if (location === item.path) continue;
      const file = path.dirname(location);
      const client = clients.find((name) => endpoints[name] === path.dirname(file));
      const found = await entry(file);
      if (!client || path.basename(file) !== path.basename(folder) ||
        found?.type !== 'link' || await fs.realpath(file) !== folder)
        throw conflict(`This skill has an external location that needs attention: ${location}`);
      const profile = await clientRoot(client);
      if (!profile.safe || profile.missing.length) throw conflict(`Could not inspect the alias: ${file}`);
      aliases.push({ client, file, found, parent: profile.parent });
    }
    return { folder, name: path.basename(folder), ...contents, aliases };
  }

  async function archiveLocation(id) {
    return observe(path.join(dataDir, 'retired', id));
  }

  function manifestStep(root, value) {
    return {
      kind: 'manifest', file: root.manifest, before: root.stat, previous: root.raw, value,
      ...(!root.location.missing.length ? { parent: root.location.parent } : {})
    };
  }

  function moveStep(from, to, source, destination, reviewedSource) {
    const parent = destination.existing === path.dirname(to) ? destination.parent : undefined;
    if (source.device !== destination.parent.device)
      throw fail('The folders are on different volumes. Choose a destination on the same volume.', 409, 'CROSS_VOLUME');
    return { kind: 'move', from, to, source, ...(parent ? { parent } : {}), ...(reviewedSource ? { reviewedSource } : {}) };
  }

  async function populate(folder, { source, content, rewrite }) {
    const main = path.join(folder, 'SKILL.md');
    if (source) {
      await workspace.copyResources(source, folder);
      content = rewrite(await readText(main));
    }
    await fs.writeFile(main, content, { flag: source ? 'w' : 'wx', mode: 0o600 });
  }

  return {
    active, inspectRoot, browseFolders, inventory, libraryNames, clientRoot, clientInventory, link, adoption, tree, entry,
    archiveLocation, directorySteps, manifestStep, moveStep, populate, scanContext,
    run: transactions.run, guard: transactions.guard, recover: transactions.recover, assertReady: transactions.assertReady,
    recovery: transactions.recovery, endpoints,
    nativeRoot: (folder) => nativeRoots.includes(path.dirname(folder)),
    overlaps: overlapping,
    target: (root, name) => path.join(root.skills.directory, name),
    libraryRoot: (root) => ({ id: root.value.id, root: root.root, identity: root.location.parent }),
    parent: physicalDirectory,
    equal: sameEntry
  };
}
