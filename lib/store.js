import fs from 'node:fs/promises';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { createLibrary } from './application/library.js';
import { createDiscovery } from './adapters/discovery.js';
import { createWorkspace } from './adapters/workspace.js';
import { createLocalData } from './adapters/local-data.js';
import { sourceRoots } from './adapters/source-roots.js';
import { createPersonalLibrary } from './adapters/personal-library.js';

export async function createStore({ homeDir, dataDir, transactionCheckpoint }) {
  homeDir = await fs.realpath(path.resolve(homeDir));
  await fs.mkdir(path.resolve(dataDir), { recursive: true, mode: 0o700 });
  dataDir = await fs.realpath(path.resolve(dataDir));
  const context = { homeDir, dataDir, roots: sourceRoots(homeDir) };
  const workspace = createWorkspace(context);
  const personalLibrary = createPersonalLibrary({ ...context, workspace, checkpoint: transactionCheckpoint });
  return createLibrary({
    discovery: createDiscovery({ ...context, personalLibrary }),
    workspace,
    personalLibrary,
    localData: createLocalData(dataDir),
    newId: randomUUID,
    now: () => new Date().toISOString()
  });
}
