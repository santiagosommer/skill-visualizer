import path from 'node:path';
import { atomicWrite, identifier, jsonRead } from './filesystem.js';
import { fail } from '../domain/skills.js';

export function createLocalData(dataDir) {
  const stateFile = path.join(dataDir, 'state.json');
  const historyPath = (id, file) =>
    path.join(dataDir, 'history', identifier(id + '\0' + file) + '.json');
  const absent = Symbol();

  async function loadStoredState() {
    const state = await jsonRead(stateFile, absent);
    if (state === absent) return null;
    if (
      !state ||
      !Array.isArray(state.projects) ||
      !state.metadata ||
      !Array.isArray(state.archives)
    ) {
      throw fail('The local data format is invalid.', 500);
    }
    return state;
  }

  return {
    loadStoredState,
    loadState: async () => (await loadStoredState()) ?? { projects: [], metadata: {}, archives: [] },
    saveState: (state) =>
      atomicWrite(stateFile, JSON.stringify(state, null, 2)),
    readHistory: (id, file) => jsonRead(historyPath(id, file), []),
    writeHistory: (id, file, revisions) =>
      atomicWrite(historyPath(id, file), JSON.stringify(revisions))
  };
}
