import fs from 'node:fs/promises';
import path from 'node:path';
import { frontmatter, sourceAccess } from '../domain/skills.js';
import { digest, identifier, inside, ignored, readText } from './filesystem.js';

const MAX_FILES = 8000;
const instructionNames = new Set([
  'AGENTS.md',
  'AGENTS.override.md',
  'CLAUDE.md',
  'CLAUDE.local.md'
]);

export function createDiscovery({ homeDir, dataDir, roots }) {
  async function scan(state) {
    const found = new Map();
    const warnings = [];
    let visited = 0;
    let bounded = false;
    async function add(file, source, kind) {
      try {
        if (kind === 'skill' && (await fs.lstat(file)).isSymbolicLink()) {
          warnings.push(
            `Skipped an individually linked SKILL.md; link the entire folder to preserve its boundaries: ${file}`
          );
          return;
        }
        const real = await fs.realpath(file);
        if (!inside(homeDir, real) && source.scope !== 'project') {
          warnings.push(`Skipped a link outside your home folder: ${file}`);
          return;
        }
        const content = await readText(real);
        const id = identifier(real);
        const sharedOriginal = found.get(id);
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
        const { writable, scope } = access;
        if (found.has(id)) {
          const item = found.get(id);
          if (!item.locations.includes(file)) item.locations.push(file);
          if (source.projectId)
            item.projectIds = [
              ...new Set([...(item.projectIds || []), source.projectId])
            ];
          if (!writable) {
            item.writable = false;
            if (scope === 'plugin' || scope === 'system') item.scope = scope;
          }
          return;
        }
        const item = {
          id,
          name: path.basename(real),
          path: real,
          source: source.source,
          scope,
          projectId: source.projectId,
          projectIds: source.projectId ? [source.projectId] : [],
          writable,
          locations: [file],
          kind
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
        found.set(id, item);
      } catch (error) {
        if (error.code !== 'ENOENT')
          warnings.push(`Could not read ${file}: ${error.message}`);
      }
    }
    async function walk(directory, source, mode, ancestors = new Set()) {
      if (visited >= MAX_FILES) {
        bounded = true;
        return;
      }
      let real;
      try {
        real = await fs.realpath(directory);
      } catch (error) {
        if (error.code !== 'ENOENT')
          warnings.push(`Could not scan ${directory}.`);
        return;
      }
      if (ancestors.has(real) || inside(dataDir, real)) return;
      const chain = new Set([...ancestors, real]);
      let entries;
      try {
        entries = await fs.readdir(directory, { withFileTypes: true });
      } catch {
        warnings.push(`Could not scan ${directory}.`);
        return;
      }
      entries.sort((a, b) => a.name.localeCompare(b.name));
      for (const entry of entries) {
        if (++visited > MAX_FILES) {
          bounded = true;
          break;
        }
        if (ignored.has(entry.name)) continue;
        const target = path.join(directory, entry.name);
        if (
          (mode === 'skills' ||
            /\/(?:\.agents|\.codex|\.claude)\/skills\//.test(target)) &&
          entry.name === 'SKILL.md'
        )
          await add(target, source, 'skill');
        if (mode === 'instructions' && instructionNames.has(entry.name))
          await add(target, source, 'instruction');
        if (entry.isDirectory()) await walk(target, source, mode, chain);
        else if (entry.isSymbolicLink() && mode === 'skills') {
          try {
            if ((await fs.stat(target)).isDirectory())
              await walk(target, source, mode, chain);
          } catch {}
        }
      }
    }
    for (const root of roots) {
      visited = 0;
      await walk(root.path, root, 'skills');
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
      for (const relative of [
        '.agents/skills',
        '.codex/skills',
        '.claude/skills'
      ]) {
        visited = 0;
        await walk(path.join(project.path, relative), source, 'skills');
      }
      visited = 0;
      await walk(project.path, source, 'instructions');
    }
    if (bounded)
      warnings.push(
        'The scan reached its entry limit. Some folders are not shown.'
      );
    return {
      skills: [...found.values()]
        .filter((item) => item.kind === 'skill')
        .sort((a, b) => a.name.localeCompare(b.name)),
      instructions: [...found.values()]
        .filter((item) => item.kind === 'instruction')
        .sort((a, b) => a.path.localeCompare(b.path)),
      projects: state.projects,
      archives: state.archives.map(
        ({ directory, aliases, ...archive }) => archive
      ),
      warnings: [...new Set(warnings)]
    };
  }

  return { scan };
}
