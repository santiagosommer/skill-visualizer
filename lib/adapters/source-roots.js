import path from 'node:path';

export function sourceRoots(homeDir) {
  return [
    {
      path: path.join(homeDir, '.agents/skills'),
      source: 'Shared',
      scope: 'personal',
      writable: true
    },
    {
      path: path.join(homeDir, '.codex/skills'),
      source: 'Codex',
      scope: 'personal',
      writable: true
    },
    {
      path: path.join(homeDir, '.claude/skills'),
      source: 'Claude',
      scope: 'personal',
      writable: true
    },
    {
      path: path.join(homeDir, '.kiro/skills'),
      source: 'Kiro',
      scope: 'personal',
      writable: false
    },
    {
      path: path.join(homeDir, '.codex/plugins/cache'),
      source: 'Codex plugin · cache',
      scope: 'plugin',
      writable: false
    },
    {
      path: path.join(homeDir, '.claude/plugins/cache'),
      source: 'Claude plugin · cache',
      scope: 'plugin',
      writable: false
    }
  ];
}
