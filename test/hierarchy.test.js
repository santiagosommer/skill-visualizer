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
