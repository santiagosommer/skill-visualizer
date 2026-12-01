import { createCatalog } from './catalog.js';
import { createPersonalWorkflows } from './personal-library.js';
import {
  fail,
  similarities,
  validateContent,
  skillContent,
  copyContent,
  validateDestination,
  updatedMetadata
} from '../domain/skills.js';

export async function createLibrary({
  discovery,
  workspace,
  localData,
  personalLibrary,
  newId,
  now
}) {
  let state = await localData.loadState();
  if (personalLibrary) {
    await personalLibrary.recover(async () => (await localData.loadState()).libraryOperation);
    state = await localData.loadState();
  }
  const personal = personalLibrary && createPersonalWorkflows({
    port: personalLibrary, getState: () => state, commitState, overview, newId, now
  });
  let writeQueue = Promise.resolve();
  let catalog = null;
  let catalogVersion = 0;

  function serial(operation) {
    return (...args) => {
      const result = writeQueue.then(async () => {
        catalogVersion++;
        try {
          if (!personalLibrary) return await operation(...args);
          return await personalLibrary.guard(async () => {
            const durable = await (localData.loadStoredState ?? localData.loadState)();
            if ((!durable && state.personalLibrary) ||
              (durable && JSON.stringify(durable) !== JSON.stringify(state)))
              throw fail('App data changed in another process. Restart this app to load the current settings.', 409, 'STALE_DEVICE_STATE');
            return operation(...args);
          });
        } finally {
          catalogVersion++;
          catalog = null;
        }
      });
      writeQueue = result.catch(() => {});
      return result;
    };
  }

  async function commitState(next) {
    await localData.saveState(next);
    state = next;
  }

  async function overview() {
    const version = catalogVersion;
    const snapshot = await discovery.scan(state);
    if (version === catalogVersion) catalog = snapshot;
    return snapshot;
  }

  const progressive = createCatalog({
    scan: (snapshot, options) => discovery.scan(snapshot, options),
    state: () => state,
    version: () => catalogVersion,
    publish: (snapshot, complete = false) => {
      if (complete || !catalog) {
        catalog = snapshot;
        return;
      }
      const combine = (key) => [
        ...new Map(
          [...catalog[key], ...snapshot[key]].map((item) => [item.id, item])
        ).values()
      ];
      catalog = {
        ...snapshot,
        skills: combine('skills'),
        instructions: combine('instructions')
      };
    }
  });

  async function lookup(id, writable = false, refresh = true) {
    if (typeof id !== 'string') throw fail('Invalid identifier.');
    const snapshot = !refresh && catalog ? catalog : await overview();
    const items = [...snapshot.skills, ...snapshot.instructions];
    const item = items.find((value) => value.id === id);
    if (!item)
      throw fail('The file is no longer available. Refresh the library.', 404);
    if (writable && !item.writable)
      throw fail('This source is read-only. Create a personal copy.', 403);
    return { item, items };
  }

  async function pluginFiles(id) {
    const { item } = await lookup(id, false, false);
    return workspace.pluginFiles(item);
  }

  async function readPluginFile(id, file) {
    const { item } = await lookup(id, false, false);
    return workspace.readPluginFile(item, file);
  }

  async function detail(id) {
    const { item, items } = await lookup(id, false, false);
    await workspace.resolveFile(item, item.path.split(/[\\/]/).pop());
    return {
      item,
      files: await workspace.fileList(item),
      similarities: similarities(item, items)
    };
  }

  async function readFile(id, file) {
    const { item } = await lookup(id, false, false);
    return workspace.readFile(item, file);
  }

  async function history(id, file) {
    const { item } = await lookup(id, false, false);
    await workspace.resolveFile(item, file);
    return { revisions: await localData.readHistory(id, file) };
  }

  async function saveFile({ id, file, content, version }) {
    validateContent(content);
    const { item } = await lookup(id, true);
    const current = await workspace.readFile(item, file);
    if (version !== current.version) {
      throw Object.assign(
        fail(
          'The file changed outside this window. Review the current version before saving.',
          409,
          'CONFLICT'
        ),
        { current }
      );
    }
    if (content === current.content) return current;
    const revisions = await localData.readHistory(id, file);
    const revision = {
      id: newId(),
      createdAt: now(),
      content: current.content
    };
    await localData.writeHistory(
      id,
      file,
      [revision, ...revisions].slice(0, 100)
    );
    return workspace.replaceFile(item, file, current, content);
  }

  async function restoreFile({ id, file, revision, version }) {
    const revisions = (await history(id, file)).revisions;
    const previous = revisions.find((value) => value.id === revision);
    if (!previous) throw fail('The revision is no longer available.', 404);
    return saveFile({ id, file, content: previous.content, version });
  }

  async function metadata({ id, ...changes }) {
    await lookup(id);
    const value = updatedMetadata(state.metadata[id] || {}, changes);
    await commitState({
      ...state,
      metadata: { ...state.metadata, [id]: value }
    });
    return { ok: true };
  }

  async function createSkill({ name, description, body, target = 'shared', selection }) {
    validateDestination(name, target);
    const content = skillContent({ name, description, body });
    if (personal?.configured()) {
      const selected = selection ?? (target === 'shared' ? undefined : { mode: 'explicit', clients: [target] });
      return personal.install({ name, selection: selected }, content);
    }
    if (selection !== undefined)
      throw fail('Choose a personal library in Settings before selecting clients.', 409);
    return workspace.installSkill({ name, target, content });
  }

  async function copySkill({ id, name, target = 'shared', selection }) {
    validateDestination(name, target);
    const { item } = await lookup(id);
    if (item.kind !== 'skill') throw fail('Only skills can be copied.');
    const rewrite = (content) => copyContent(content, name, item.description);
    const copiedFrom = {
      name: item.name, path: item.path, source: item.source, copiedAt: now()
    };
    if (personal?.configured()) {
      const selected = selection ?? (target === 'shared' ? undefined : { mode: 'explicit', clients: [target] });
      return personal.install({ name, selection: selected, source: item, rewrite }, undefined, copiedFrom);
    }
    if (selection !== undefined)
      throw fail('Choose a personal library in Settings before selecting clients.', 409);
    return workspace.installSkill(
      { name, target, source: item, rewrite },
      async (installed) => {
        await commitState({
          ...state,
          metadata: { ...state.metadata, [installed.id]: { copiedFrom } }
        });
      }
    );
  }

  async function retireSkill({ id }) {
    const { item, items } = await lookup(id, true);
    if (item.kind !== 'skill' || item.scope !== 'personal')
      throw fail('Only personal skills can be retired.', 403);
    if (item.library?.status === 'registered') return personal.retire(item);
    const archive = { archiveId: newId(), retiredAt: now() };
    return workspace.retireSkill(item, items, archive, async (value) => {
      await commitState({ ...state, archives: [...state.archives, value] });
    });
  }

  async function restoreSkill({ archiveId }) {
    const archive = state.archives.find((value) => value.id === archiveId);
    if (!archive) throw fail('The retired skill was not found.', 404);
    if (archive.libraryId) return personal.restore(archive);
    return workspace.restoreSkill(archive, async () => {
      await commitState({
        ...state,
        archives: state.archives.filter((value) => value.id !== archiveId)
      });
    });
  }

  async function addProject({ path }) {
    const project = await workspace.resolveProject(path);
    const existing = state.projects.find(
      (value) => value.path === project.path
    );
    if (existing) return existing;
    await commitState({ ...state, projects: [...state.projects, project] });
    return project;
  }

  async function createInstruction({
    scope,
    client,
    projectId,
    directory = '',
    content
  }) {
    if (
      !['global', 'project'].includes(scope) ||
      !['codex', 'claude'].includes(client)
    )
      throw fail('Invalid scope or client.');
    validateContent(content);
    if (!content.trim()) throw fail('Add valid instructions.');
    const project = state.projects.find((value) => value.id === projectId);
    if (scope === 'project' && !project) throw fail('Select a project.', 404);
    return workspace.createInstruction({
      scope,
      client,
      project,
      directory,
      content
    });
  }

  return {
    overview,
    pluginFiles,
    readPluginFile,
    catalog: progressive.read,
    refreshCatalog: progressive.refresh,
    ...(personal ? {
      librarySettings: personal.settings,
      browseLibraryFolders: personal.browseFolders,
      reviewLibrary: personal.review,
      applyLibrary: serial(personal.apply)
    } : {}),
    detail,
    readFile,
    history,
    saveFile: serial(saveFile),
    restoreFile: serial(restoreFile),
    metadata: serial(metadata),
    createSkill: serial(createSkill),
    copySkill: serial(copySkill),
    retireSkill: serial(retireSkill),
    restoreSkill: serial(restoreSkill),
    addProject: serial(addProject),
    createInstruction: serial(createInstruction)
  };
}
