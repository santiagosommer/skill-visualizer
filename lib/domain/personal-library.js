import { fail } from './skills.js';

export const clientNames = {
  codex: 'Codex',
  claude: 'Claude Code',
  kiro: 'Kiro'
};
export const clients = Object.keys(clientNames);
export const manifestName = '.skill-library.json';

const object = (value) => value && typeof value === 'object' && !Array.isArray(value);
const only = (value, keys) => Object.keys(value).every((key) => keys.includes(key));
const identifier = (value) => typeof value === 'string' &&
  /^[a-zA-Z0-9_-]{1,128}$/.test(value) && !Object.hasOwn(Object.prototype, value);

export function skillFolder(value) {
  return typeof value === 'string' &&
    /^[^./\\\x00-\x1f][^/\\\x00-\x1f]*$/u.test(value) &&
    !['synced', 'node_modules', 'dist', 'build', 'venv', 'coverage'].includes(value.toLowerCase()) &&
    !value.toLowerCase().startsWith('anthropic-skills');
}

export function selection(value = { mode: 'all' }) {
  if (object(value) && value.mode === 'all' && only(value, ['mode']))
    return { mode: 'all' };
  if (object(value) && value.mode === 'explicit' && only(value, ['mode', 'clients']) &&
    Array.isArray(value.clients) && new Set(value.clients).size === value.clients.length &&
    value.clients.every((client) => clients.includes(client)))
    return { mode: 'explicit', clients: clients.filter((client) => value.clients.includes(client)) };
  throw fail('Choose all connected clients or a list of specific clients.');
}

export function validateManifest(value) {
  const invalid = () => fail('The library manifest is invalid or uses an unsupported version.', 409, 'INVALID_MANIFEST');
  if (!object(value) || !only(value, ['version', 'id', 'skills']) || value.version !== 1 ||
    !identifier(value.id) || !Array.isArray(value.skills)) throw invalid();
  const ids = new Set();
  const paths = new Set();
  const skills = value.skills.map((skill) => {
    if (!object(skill) || !only(skill, ['id', 'path', 'selection']) || !identifier(skill.id) ||
      typeof skill.path !== 'string' || !skill.path.startsWith('skills/') ||
      !skillFolder(skill.path.slice(7)) || !Object.hasOwn(skill, 'selection')) throw invalid();
    const key = skill.path.normalize('NFC').toLowerCase();
    if (ids.has(skill.id) || paths.has(key)) throw invalid();
    ids.add(skill.id);
    paths.add(key);
    try {
      return { ...skill, selection: selection(skill.selection) };
    } catch {
      throw invalid();
    }
  });
  return { version: 1, id: value.id, skills };
}

export function automaticCompatibility(connection) {
  return Object.values(connection?.evidence ?? {}).some((fact) => fact.documented || fact.status === 'confirmed');
}

export function targets(value, connected, reviewed = false) {
  return clients.filter((client) => connected[client] &&
    (reviewed || automaticCompatibility(connected[client])) &&
    (value.mode === 'all' || value.clients.includes(client)));
}

export function compatibility(client, value, measuredAt) {
  if (!clients.includes(client)) throw fail('Select a supported client.');
  if (client === 'claude') return { documented: true };
  const surface = value?.surface;
  const version = typeof value?.version === 'string' ? value.version.trim() : '';
  if (!(client === 'codex' ? ['cli', 'desktop'] : ['cli', 'ide']).includes(surface) ||
    !version || version.length > 80 ||
    !['trial', 'confirmed'].includes(value?.status))
    throw fail('Enter the installed version and surface, then choose trial or confirmed.');
  return { surface, version, status: value.status, recordedAt: measuredAt };
}
