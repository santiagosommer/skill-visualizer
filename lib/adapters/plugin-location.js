import path from 'node:path';
import { identifier, inside } from './filesystem.js';

export function pluginLocation(file, roots) {
  const cache = roots.find(
    (root) => root.scope === 'plugin' && inside(root.path, file)
  );
  if (!cache) return null;
  const parts = path.relative(cache.path, file).split(path.sep);
  if (parts.length < 4) return null;
  const prefix = parts.slice(0, parts[2] === 'skills' ? 2 : 3);
  const directory = path.join(cache.path, ...prefix);
  return {
    id: identifier(directory),
    provider: prefix.length > 2 ? prefix[0] : '',
    appProvided: cache.source.startsWith('Codex') && ['openai-bundled', 'openai-curated', 'openai-curated-remote', 'openai-primary-runtime'].includes(prefix[0]),
    name: prefix.length > 2 ? prefix.at(-2) : prefix[0],
    version: prefix.length > 1 ? prefix.at(-1) : '',
    client: cache.source.startsWith('Claude') ? 'Claude' : 'Codex',
    path: directory
  };
}
