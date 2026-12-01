import test from 'node:test';
import assert from 'node:assert/strict';
import { buildHierarchy, renderHierarchy } from '../public/hierarchy.js';

const projects = [
  { id: 'outer', name: 'repo', path: '/repo' },
  { id: 'inner', name: 'package', path: '/repo/packages/a' }
];
const shared = {
  id: 'original',
  kind: 'skill',
  name: '<review>',
  writable: true,
  locations: [
    '/repo/skills/review/SKILL.md',
    '/repo/packages/a/skills/link/SKILL.md'
  ],
  discoveredAt: [
    {
      path: '/repo/skills/review/SKILL.md',
      scope: 'project',
      projectId: 'outer'
    },
    {
      path: '/repo/packages/a/skills/link/SKILL.md',
      scope: 'project',
      projectId: 'inner'
    }
  ]
};
const flatten = (node) => [...node.leaves, ...node.children.flatMap(flatten)];

test('hierarchy uses exact occurrence provenance across nested projects and shared originals', () => {
  const roots = buildHierarchy([shared], projects, { section: 'projects' });
  assert.equal(roots.length, 2);
  const leaves = roots.flatMap(flatten);
  assert.equal(leaves.length, 2);
  assert.equal(leaves[0].item.id, leaves[1].item.id);
  assert.notEqual(leaves[0].key, leaves[1].key);
  assert.equal(
    buildHierarchy([shared], projects, {
      section: 'projects',
      projectId: 'inner'
    }).length,
    1
  );
  const html = renderHierarchy(roots, { filtered: true });
  assert.match(html, /&lt;review&gt;/);
  assert.doesNotMatch(html, /<review>/);
  assert.match(html, /data-action="select"/);
});

test('project trees mix instruction and skill leaves, while instructions exclude skills', () => {
  const instruction = {
    id: 'rules',
    kind: 'instruction',
    name: 'AGENTS.md',
    locations: ['/repo/AGENTS.md'],
    discoveredAt: [
      { path: '/repo/AGENTS.md', scope: 'project', projectId: 'outer' }
    ],
    writable: true
  };
  const global = {
    ...instruction,
    id: 'global',
    locations: ['/home/.codex/AGENTS.md'],
    discoveredAt: [{ path: '/home/.codex/AGENTS.md', scope: 'global' }]
  };
  const mixed = buildHierarchy([shared, instruction, global], projects, {
    section: 'projects'
  });
  assert.equal(mixed.flatMap(flatten).length, 3);
  const instructions = buildHierarchy([shared, instruction, global], projects, {
    section: 'instructions'
  });
  assert.equal(instructions.flatMap(flatten).length, 2);
  assert.ok(instructions.some((x) => x.key === 'global'));
});

test('personal hierarchy groups source roots and keeps shared aliases out of project branches', () => {
  const personal = {
    id: 'shared-personal',
    kind: 'skill',
    name: 'review',
    writable: true,
    locations: [
      '/home/user/.agents/skills/review/SKILL.md',
      '/home/user/.claude/skills/review/SKILL.md',
      '/repo/skills/alias/SKILL.md'
    ],
    discoveredAt: [
      { path: '/home/user/.agents/skills/review/SKILL.md', scope: 'personal' },
      { path: '/home/user/.claude/skills/review/SKILL.md', scope: 'personal' },
      {
        path: '/repo/skills/alias/SKILL.md',
        scope: 'project',
        projectId: 'outer'
      }
    ]
  };
  const roots = buildHierarchy([personal, shared], projects, {
    section: 'personal'
  });
  assert.deepEqual(
    roots.map((root) => root.label),
    ['~/.agents/skills', '~/.claude/skills']
  );
  const leaves = roots.flatMap(flatten);
  assert.equal(leaves.length, 2);
  assert.ok(leaves.every((leaf) => leaf.item.id === personal.id));
  assert.ok(leaves.every((leaf) => leaf.label === 'SKILL.md'));
  assert.notEqual(leaves[0].key, leaves[1].key);
  assert.match(renderHierarchy(roots), /Linked original/);
});

test('folders are collapsed by default and explicit expand/collapse controls apply to all levels', () => {
  const roots = buildHierarchy([shared], projects, { section: 'projects' });
  assert.doesNotMatch(renderHierarchy(roots), /<details[^>]* open>/);
  assert.match(
    renderHierarchy(roots, { expandAll: true }),
    /<details[^>]* open>/
  );
  assert.doesNotMatch(
    renderHierarchy(roots, { filtered: true, collapseAll: true }),
    /<details[^>]* open>/
  );
});

test('plugin tree groups multiple skills by plugin and replaces them with lazily loaded files', () => {
  const plugin = {
    id: 'plugin-id',
    name: 'example',
    client: 'Codex',
    version: '1',
    path: '/home/.codex/plugins/cache/provider/example/1'
  };
  const item = {
    id: 'plugin-skill',
    kind: 'skill',
    name: 'review',
    scope: 'plugin',
    writable: false,
    plugin,
    path: plugin.path + '/skills/review/SKILL.md',
    locations: [plugin.path + '/skills/review/SKILL.md']
  };
  const other = {
    ...item,
    id: 'plugin-other',
    path: plugin.path + '/skills/other/SKILL.md',
    locations: [plugin.path + '/skills/other/SKILL.md']
  };
  const roots = buildHierarchy([item, other], [], { section: 'plugins' });
  assert.equal(roots.length, 1);
  assert.equal(roots[0].pluginItem.plugin.id, plugin.id);
  const loaded = buildHierarchy([item, other], [], {
    section: 'plugins',
    pluginFiles: new Map([
      [
        'plugin:plugin-id',
        {
          files: [{ path: 'README.md' }, { path: '.claude-plugin/plugin.json' }]
        }
      ]
    ])
  });
  assert.equal(loaded.flatMap(flatten).length, 2);
  assert.match(renderHierarchy(loaded), /data-action="plugin-file"/);
  assert.match(renderHierarchy(loaded), /README.md/);
});
