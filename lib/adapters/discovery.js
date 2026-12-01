import { pluginLocation } from './plugin-location.js';
import fs from 'node:fs/promises';
import path from 'node:path';
import { frontmatter, sourceAccess } from '../domain/skills.js';
import { digest, identifier, inside, ignored, readText } from './filesystem.js';

const instructionNames = new Set([
  'AGENTS.md',
  'AGENTS.override.md',
  'CLAUDE.md',
  'CLAUDE.local.md'
]);

export function createDiscovery({ homeDir, dataDir, roots, personalLibrary }) {
  async function scan(state, { onProgress } = {}) {
    let lastProgress = 0;
    const library = await personalLibrary?.scanContext(state.personalLibrary);
    function publish(force = false) {
      if (onProgress && (force || Date.now() - lastProgress > 150)) {
        lastProgress = Date.now();
        onProgress(structuredClone(snapshot()));
      }
    }
    const found = new Map();
    const warnings = [];
    if (library?.warning) warnings.push(library.warning);
    async function add(file, source, kind) {
      try {
        if (kind === 'skill' && (await fs.lstat(file)).isSymbolicLink()) {
          warnings.push(
            `Skipped an individually linked SKILL.md; link the entire folder to preserve its boundaries: ${file}`
          );
          return;
        }
        const real = await fs.realpath(file);
        const canonical = kind === 'skill' && library?.entries.get(real);
        if (!canonical && !inside(homeDir, real) && source.scope !== 'project') {
          warnings.push(`Skipped a link outside your home folder: ${file}`);
          return;
        }
        let id = canonical?.id || identifier(real);
        if (!canonical && library?.reservedIds.has(id)) {
          let salt = 0;
          do id = identifier(`original\0${salt++}\0${real}`);
          while (library.reservedIds.has(id));
        }
        const occurrence = {
          path: file,
          scope: source.scope,
          ...(source.canonical ? { root: source.path } : {}),
          ...(source.projectId ? { projectId: source.projectId } : {})
        };
        const sharedOriginal = found.get(real);
        const access = sourceAccess({
          file,
          real,
          source,
          withinProject:
            source.scope !== 'project' || inside(source.root, real),
          knownPersonal:
            sharedOriginal &&
            ['personal', 'global'].includes(sharedOriginal.scope)
        });
        if (access.external) warnings.push(`Read-only external link: ${file}`);
        const { scope } = access;
        const native = kind === 'skill' && !canonical && library?.configured &&
          (source.scope === 'personal' || library.oldRoots.some((root) => inside(root, real)));
        const writable = canonical
          ? canonical.status === 'registered' && scope === 'personal'
          : access.writable && !native;
        if (sharedOriginal) {
          const item = sharedOriginal;
          if (!item.locations.includes(file)) item.locations.push(file);
          if (
            !item.discoveredAt.some(
              (value) =>
                value.path === file && value.projectId === source.projectId
            )
          )
            item.discoveredAt.push(occurrence);
          if (source.projectId)
            item.projectIds = [
              ...new Set([...(item.projectIds || []), source.projectId])
            ];
          if (!writable && (!canonical || ['plugin', 'system'].includes(scope))) {
            item.writable = false;
            if (scope === 'plugin' || scope === 'system') {
              item.scope = scope;
              delete item.library;
            }
          }
          publish();
          return;
        }
        const content = await readText(real);
        const plugin = pluginLocation(real, roots);
        const item = {
          ...(plugin ? { plugin } : {}),
          appProvided: plugin?.appProvided === true || inside(path.join(homeDir, '.codex/skills/.system'), real),
          id,
          name: path.basename(real),
          path: real,
          source: source.source,
          scope,
          projectId: source.projectId,
          projectIds: source.projectId ? [source.projectId] : [],
          writable,
          locations: [file],
          discoveredAt: [occurrence],
          kind
        };
        if (canonical) item.library = { status: canonical.status, selection: canonical.selection };
        else if (native && scope === 'personal') item.library = {
          status: 'native',
          adoptable: personalLibrary.nativeRoot(path.dirname(real))
        };
        if (kind === 'skill')
          Object.assign(
            item,
            frontmatter(content, path.basename(path.dirname(real))),
            {
              content,
              hash: digest(content),
              category: '',
              tags: [],
              favorite: false
            },
            state.metadata[id] || {}
          );
        else {
          item.client = /CLAUDE/.test(path.basename(file)) ? 'claude' : 'codex';
          item.imports = [...content.matchAll(/(?:^|\s)@([^\s`]+\.md)/gm)].map(
            (match) => match[1]
          );
        }
        found.set(real, item);
        publish();
      } catch (error) {
        if (error.code !== 'ENOENT')
          warnings.push(`Could not read ${file}: ${error.message}`);
      }
    }
    async function walk(directory, source, mode) {
      let rootReal;
      try {
        rootReal = await fs.realpath(directory);
      } catch (error) {
        if (error.code !== 'ENOENT')
          warnings.push(`Could not scan ${directory}.`);
        return;
      }
      const pending = [
        {
          directory,
          real: rootReal,
          ancestors: new Set(),
          skills: mode === 'skills'
        }
      ];
      while (pending.length) {
        const current = pending.pop();
        if (
          current.ancestors.has(current.real) ||
          inside(dataDir, current.real)
        )
          continue;
        const ancestors = new Set([...current.ancestors, current.real]);
        let entries;
        try {
          entries = await fs.readdir(current.directory, {
            withFileTypes: true
          });
        } catch {
          warnings.push(`Could not scan ${current.directory}.`);
          continue;
        }
        for (const entry of entries) {
          if (ignored.has(entry.name)) continue;
          const target = path.join(current.directory, entry.name);
          if (entry.name === 'SKILL.md') await add(target, source, 'skill');
          if (mode === 'project' && instructionNames.has(entry.name))
            await add(target, source, 'instruction');
          const skills =
            current.skills || entry.name.toLowerCase() === 'skills';
          if (entry.isDirectory()) {
            pending.push({
              directory: target,
              real: path.join(current.real, entry.name),
              ancestors,
              skills
            });
          } else if (entry.isSymbolicLink() && skills) {
            try {
              if ((await fs.stat(target)).isDirectory()) {
                pending.push({
                  directory: target,
                  real: await fs.realpath(target),
                  ancestors,
                  skills
                });
              }
            } catch (error) {
              if (error.code !== 'ENOENT')
                warnings.push(`Could not scan ${target}.`);
            }
          }
        }
      }
    }
    if (library?.root) {
      const source = { path: library.root, source: 'Library', scope: 'personal', writable: true, canonical: true };
      for (const file of library.entries.keys()) await add(file, source, 'skill');
      publish(true);
    }
    for (const root of roots) {
      await walk(root.path, root, 'skills');
      publish(true);
    }
    for (const filename of [
      '.codex/AGENTS.md',
      '.codex/AGENTS.override.md',
      '.claude/CLAUDE.md'
    ])
      await add(
        path.join(homeDir, filename),
        { source: 'Global', scope: 'global', writable: true },
        'instruction'
      );
    for (const project of state.projects) {
      const source = {
        scope: 'project',
        source: project.name,
        projectId: project.id,
        root: project.path,
        writable: true
      };
      await walk(project.path, source, 'project');
      publish(true);
    }
    publish(true);
    return snapshot();

    function snapshot() {
      return {
        skills: [...found.values()]
          .filter((item) => item.kind === 'skill')
          .sort((a, b) => a.name.localeCompare(b.name)),
        instructions: [...found.values()]
          .filter((item) => item.kind === 'instruction')
          .sort((a, b) => a.path.localeCompare(b.path)),
        projects: state.projects,
        archives: state.archives.map(
          ({ directory, aliases, entry, previousClients, ...archive }) => archive
        ),
        warnings: [...new Set(warnings)]
      };
    }
  }

  return { scan };
}
