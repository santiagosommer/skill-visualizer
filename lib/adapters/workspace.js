import { pluginLocation } from './plugin-location.js';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fail } from '../domain/skills.js';
import {
  atomicWrite,
  digest,
  exists,
  identifier,
  ignored,
  inside,
  readText
} from './filesystem.js';

export function createWorkspace({ homeDir, dataDir, roots }) {
  async function resolveFile(item, relative) {
    if (
      typeof relative !== 'string' ||
      !relative ||
      relative.includes('\0') ||
      path.isAbsolute(relative) ||
      relative.split(/[\\/]/).includes('..')
    )
      throw fail('Invalid file path.', 400);
    if (
      item.kind === 'instruction' &&
      relative !== path.basename(item.path) &&
      !item.locations.some((location) => path.basename(location) === relative)
    )
      throw fail('The file does not belong to these instructions.', 403);
    const base = path.dirname(item.path);
    const candidate =
      item.kind === 'instruction' ? item.path : path.resolve(base, relative);
    if (!inside(base, candidate))
      throw fail('The file is outside the skill folder.', 403);
    const real = await fs.realpath(candidate).catch((error) => {
      if (error.code === 'ENOENT') throw fail('File not found.', 404);
      throw error;
    });
    if (!inside(base, real))
      throw fail('Links to external files cannot be edited.', 403);
    if (item.kind === 'instruction' && real !== item.path)
      throw fail('The file target changed. Refresh the library.', 409);
    return real;
  }

  async function pluginRoot(item) {
    const plugin = pluginLocation(item.path, roots);
    if (!plugin || !['plugin', 'system'].includes(item.scope))
      throw fail('This file does not belong to a known plugin.', 403);
    const root = await fs.realpath(plugin.path);
    if (root !== plugin.path)
      throw fail('The plugin folder target changed. Refresh the library.', 409);
    return plugin;
  }

  async function pluginFiles(item) {
    const plugin = await pluginRoot(item);
    const files = [];
    const pending = [plugin.path];
    const seen = new Set([plugin.path]);
    while (pending.length) {
      const folder = pending.pop();
      for (const entry of await fs.readdir(folder, { withFileTypes: true })) {
        if (ignored.has(entry.name)) continue;
        const file = path.join(folder, entry.name);
        const real = await fs.realpath(file).catch(() => null);
        if (!real || !inside(plugin.path, real) || seen.has(real)) continue;
        seen.add(real);
        const stat = await fs.stat(real);
        if (stat.isDirectory()) pending.push(real);
        else if (stat.isFile())
          files.push({
            path: path.relative(plugin.path, file),
            size: stat.size
          });
      }
    }
    files.sort((a, b) => a.path.localeCompare(b.path));
    return { plugin, files };
  }

  async function readPluginFile(item, relative) {
    const plugin = await pluginRoot(item);
    if (
      typeof relative !== 'string' ||
      !relative ||
      relative.includes('\0') ||
      path.isAbsolute(relative) ||
      relative.split(/[\\/]/).includes('..')
    )
      throw fail('Invalid file path.');
    const target = path.resolve(plugin.path, relative);
    if (!inside(plugin.path, target))
      throw fail('The file is outside the plugin folder.', 403);
    const real = await fs.realpath(target);
    if (!inside(plugin.path, real))
      throw fail('Links outside the plugin cannot be opened.', 403);
    return { content: await readText(real), path: real };
  }

  async function fileList(item) {
    if (item.kind === 'instruction')
      return [
        {
          path: path.basename(item.path),
          size: (await fs.stat(item.path)).size
        }
      ];
    const base = path.dirname(item.path);
    const output = [];
    const seen = new Set();
    async function visit(folder, depth = 0) {
      if (depth > 12 || output.length > 1500) return;
      for (const entry of await fs.readdir(folder, { withFileTypes: true })) {
        if (
          ignored.has(entry.name) ||
          entry.name.startsWith('.skill-visualizer-')
        )
          continue;
        const file = path.join(folder, entry.name);
        const real = await fs.realpath(file).catch(() => null);
        if (!real || !inside(base, real) || seen.has(real)) continue;
        seen.add(real);
        const stat = await fs.stat(real);
        if (stat.isDirectory()) await visit(file, depth + 1);
        else if (stat.isFile())
          output.push({ path: path.relative(base, file), size: stat.size });
      }
    }
    await visit(base);
    return output.sort((a, b) =>
      a.path === 'SKILL.md'
        ? -1
        : b.path === 'SKILL.md'
          ? 1
          : a.path.localeCompare(b.path)
    );
  }

  async function readFile(item, file) {
    const target = await resolveFile(item, file);
    const content = await readText(target);
    return { content, version: digest(content), path: target };
  }

  async function replaceFile(item, file, current, content) {
    if (
      (await resolveFile(item, file)) !== current.path ||
      digest(await readText(current.path)) !== current.version
    ) {
      throw fail('The file changed while saving. Reload it.', 409, 'CONFLICT');
    }
    await atomicWrite(
      current.path,
      content,
      (await fs.stat(current.path)).mode & 0o777
    );
    return { content, version: digest(content), path: current.path };
  }

  function skillLocation(name, target) {
    const root = path.join(
      homeDir,
      target === 'shared'
        ? '.agents/skills'
        : target === 'codex'
          ? '.codex/skills'
          : '.claude/skills'
    );
    return {
      directory: path.join(root, name),
      alias:
        target === 'shared' ? path.join(homeDir, '.claude/skills', name) : null
    };
  }

  async function prepareLocation(name, target) {
    const location = skillLocation(name, target);
    for (const value of [location.directory, location.alias].filter(Boolean))
      if (await exists(value))
        throw fail(
          'A skill or link with that name already exists at the destination.',
          409
        );
    for (const value of [location.directory, location.alias].filter(Boolean)) {
      await fs.mkdir(path.dirname(value), { recursive: true });
      if (!inside(homeDir, await fs.realpath(path.dirname(value))))
        throw fail('The destination points outside your home folder.', 403);
    }
    return location;
  }

  async function installSkill(
    { name, target, content, source, rewrite },
    recordInstalled = async () => {}
  ) {
    const location = await prepareLocation(name, target);
    await fs.mkdir(location.directory);
    let aliasCreated = false;
    try {
      const main = path.join(location.directory, 'SKILL.md');
      if (source) {
        await copyResources(source, location.directory);
        content = rewrite(await readText(main));
      }
      await fs.writeFile(main, content, {
        flag: source ? 'w' : 'wx',
        mode: 0o600
      });
      if (location.alias) {
        await fs.symlink(location.directory, location.alias, 'dir');
        aliasCreated = true;
      }
      const installed = {
        id: identifier(
          await fs.realpath(path.join(location.directory, 'SKILL.md'))
        )
      };
      await recordInstalled(installed);
      return installed;
    } catch (error) {
      if (aliasCreated) await fs.unlink(location.alias);
      await fs.rm(location.directory, { recursive: true, force: true });
      throw error;
    }
  }

  async function copyResources(item, directory) {
    const base = path.dirname(item.path);
    let count = 0;
    let bytes = 0;
    async function copy(source, destination, chain = new Set()) {
      const real = await fs.realpath(source);
      if (!inside(base, real))
        throw fail(
          'The skill links to external resources. It was not copied.',
          403
        );
      if (chain.has(real)) throw fail('The skill contains a link cycle.');
      const stat = await fs.stat(real);
      if (
        ++count > 1500 ||
        (bytes += stat.isFile() ? stat.size : 0) > 40 * 1024 * 1024
      )
        throw fail(
          'The skill exceeds the copy limit of 40 MB or 1500 files.',
          413
        );
      if (stat.isDirectory()) {
        await fs.mkdir(destination, { recursive: true });
        for (const entry of await fs.readdir(real))
          if (!ignored.has(entry))
            await copy(
              path.join(real, entry),
              path.join(destination, entry),
              new Set([...chain, real])
            );
      } else if (stat.isFile()) {
        await fs.copyFile(real, destination, fs.constants.COPYFILE_EXCL);
        await fs.chmod(destination, stat.mode & 0o777);
      } else throw fail('The skill contains a resource that cannot be copied.');
    }
    for (const entry of await fs.readdir(base))
      if (!ignored.has(entry))
        await copy(path.join(base, entry), path.join(directory, entry));
  }

  async function retireSkill(
    item,
    items,
    { archiveId, retiredAt },
    recordArchive
  ) {
    const original = path.dirname(item.path);
    if (
      roots.some((root) => root.path === original) ||
      roots.some((root) => inside(original, root.path))
    )
      throw fail(
        'A folder containing an entire library cannot be retired.',
        403
      );
    if (
      items.some(
        (other) => other.id !== item.id && inside(original, other.path)
      )
    )
      throw fail(
        'This folder contains other skills. Retire them separately first.',
        409
      );
    const aliases = [];
    for (const location of item.locations) {
      if (location === item.path) continue;
      const folder = path.dirname(location);
      if ((await fs.lstat(folder)).isSymbolicLink())
        aliases.push({
          path: folder,
          target: await fs.readlink(folder),
          parentReal: await fs.realpath(path.dirname(folder)),
          type: 'dir'
        });
      else if ((await fs.lstat(location)).isSymbolicLink())
        aliases.push({
          path: location,
          target: await fs.readlink(location),
          parentReal: await fs.realpath(path.dirname(location)),
          type: 'file'
        });
      else
        throw fail(
          'Could not determine how to restore a shared location.',
          409
        );
    }
    const directory = path.join(dataDir, 'retired', archiveId);
    await fs.mkdir(path.dirname(directory), { recursive: true });
    const archive = {
      id: archiveId,
      skillId: item.id,
      name: item.name,
      originalPath: original,
      originalParent: await fs.realpath(path.dirname(original)),
      retiredAt,
      locations: item.locations,
      directory,
      aliases
    };
    await fs.rename(original, directory).catch((error) => {
      if (error.code === 'EXDEV')
        throw fail(
          'The file is on another volume. The skill was not retired.',
          409
        );
      throw error;
    });
    const removed = [];
    try {
      for (const alias of aliases) {
        await fs.unlink(alias.path);
        removed.push(alias);
      }
      await recordArchive(archive);
    } catch (error) {
      await fs.rename(directory, original);
      for (const alias of removed)
        await fs.symlink(alias.target, alias.path, alias.type);
      throw error;
    }
    return { id: archiveId };
  }

  async function restoreSkill(archive, removeArchive) {
    for (const destination of [
      archive.originalPath,
      ...archive.aliases.map((alias) => alias.path)
    ])
      if (await exists(destination))
        throw fail(
          'An original location is occupied. The skill was not restored.',
          409
        );
    await fs.mkdir(path.dirname(archive.originalPath), { recursive: true });
    if (
      (await fs.realpath(path.dirname(archive.originalPath))) !==
      archive.originalParent
    )
      throw fail(
        'The original folder target changed. The skill was not restored.',
        409
      );
    for (const alias of archive.aliases) {
      await fs.mkdir(path.dirname(alias.path), { recursive: true });
      if ((await fs.realpath(path.dirname(alias.path))) !== alias.parentReal)
        throw fail(
          'A shared folder target changed. The skill was not restored.',
          409
        );
    }
    await fs.rename(archive.directory, archive.originalPath);
    const created = [];
    try {
      for (const alias of archive.aliases) {
        await fs.mkdir(path.dirname(alias.path), { recursive: true });
        await fs.symlink(alias.target, alias.path, alias.type);
        created.push(alias);
      }
      await removeArchive();
    } catch (error) {
      for (const alias of created) await fs.unlink(alias.path);
      await fs.rename(archive.originalPath, archive.directory);
      throw error;
    }
    return { id: archive.skillId };
  }

  async function resolveProject(input) {
    if (typeof input !== 'string' || !input.trim())
      throw fail('Enter the project folder.');
    const expanded =
      input === '~'
        ? homeDir
        : input.startsWith('~/')
          ? path.join(homeDir, input.slice(2))
          : input;
    if (!path.isAbsolute(expanded))
      throw fail('Use an absolute path for the project.');
    const real = await fs.realpath(expanded).catch(() => {
      throw fail('The project folder does not exist.', 404);
    });
    if (!(await fs.stat(real)).isDirectory())
      throw fail('The project must be a folder.');
    if (
      real === homeDir ||
      real === path.parse(real).root ||
      inside(dataDir, real)
    )
      throw fail(
        'Select a specific project rather than the home or data folder.'
      );
    return { id: identifier(real), name: path.basename(real), path: real };
  }

  async function createInstruction({
    scope,
    client,
    project,
    directory = '',
    content
  }) {
    let base;
    let destination;
    if (scope === 'global') {
      base = path.join(homeDir, client === 'codex' ? '.codex' : '.claude');
      destination = path.join(
        base,
        client === 'codex' ? 'AGENTS.md' : 'CLAUDE.md'
      );
    } else {
      if (!project) throw fail('Select a project.', 404);
      if (
        typeof directory !== 'string' ||
        path.isAbsolute(directory) ||
        directory.split(/[\\/]/).includes('..') ||
        directory.includes('\0')
      )
        throw fail('The subfolder must be inside the project.');
      base = project.path;
      const folder = path.resolve(base, directory);
      if (!inside(base, folder))
        throw fail('The subfolder is outside the project.', 403);
      const realFolder = await fs.realpath(folder).catch(() => {
        throw fail('The subfolder does not exist yet.', 404);
      });
      if (!inside(base, realFolder))
        throw fail('The subfolder links outside the project.', 403);
      destination = path.join(
        realFolder,
        client === 'codex' ? 'AGENTS.md' : 'CLAUDE.md'
      );
    }
    await fs.mkdir(path.dirname(destination), { recursive: true });
    if (
      scope === 'global' &&
      !inside(homeDir, await fs.realpath(path.dirname(destination)))
    )
      throw fail('The global destination is outside your home folder.', 403);
    if (await exists(destination))
      throw fail('An instruction file already exists at that location.', 409);
    await fs.writeFile(destination, content, { flag: 'wx', mode: 0o600 });
    return { id: identifier(await fs.realpath(destination)) };
  }

  return {
    pluginFiles,
    readPluginFile,
    resolveFile,
    readFile,
    replaceFile,
    fileList,
    installSkill,
    copyResources,
    retireSkill,
    restoreSkill,
    resolveProject,
    createInstruction
  };
}
