import { esc } from './render-content.js';

export function buildHierarchy(
  items,
  projects,
  { section, projectId = '' } = {}
) {
  const roots = new Map();
  const folder = (key, label) => ({
    key,
    label,
    children: new Map(),
    leaves: []
  });
  for (const item of items) {
    const occurrences =
      item.discoveredAt ||
      item.locations.map((path) => ({
        path,
        scope: item.scope,
        projectId: item.projectId
      }));
    for (const occurrence of occurrences) {
      const project = projects.find(
        (value) => value.id === occurrence.projectId
      );
      if (projectId && project && project.id !== projectId) continue;
      if (section === 'projects' && !project) continue;
      if (section === 'instructions' && item.kind === 'skill') continue;
      const rootKey = project ? `project:${project.id}` : 'global';
      if (!project && occurrence.scope === 'project') continue;
      const location = occurrence.path.replaceAll('\\', '/');
      const base = project?.path.replaceAll('\\', '/').replace(/\/$/, '');
      if (base && !location.startsWith(base + '/')) continue;
      const relative = base
        ? location.slice(base.length + 1)
        : location.split('/').slice(-2).join('/');
      const parts = relative.split('/').filter(Boolean);
      if (!roots.has(rootKey))
        roots.set(
          rootKey,
          folder(rootKey, project?.name || 'Global instructions')
        );
      let parent = roots.get(rootKey);
      for (const part of parts.slice(0, -1)) {
        const key = `${parent.key}/${part}`;
        if (!parent.children.has(key))
          parent.children.set(key, folder(key, part));
        parent = parent.children.get(key);
      }
      const key = `${rootKey}:${location}:${item.id}`;
      if (!parent.leaves.some((leaf) => leaf.key === key))
        parent.leaves.push({
          key,
          item,
          path: occurrence.path,
          label: parts.at(-1)
        });
    }
  }
  const sort = (node, root = false) => {
    let result = {
      ...node,
      children: [...node.children.values()]
        .sort((a, b) => a.label.localeCompare(b.label))
        .map((child) => sort(child)),
      leaves: node.leaves.sort((a, b) => a.label.localeCompare(b.label))
    };
    if (!root && !result.leaves.length && result.children.length === 1) {
      const child = result.children[0];
      result = { ...child, label: `${result.label}/${child.label}` };
    }
    return result;
  };
  return [...roots.values()]
    .sort((a, b) => a.label.localeCompare(b.label))
    .map((node) => sort(node, true));
}

export function renderHierarchy(
  nodes,
  {
    selected,
    expanded = new Set(),
    collapsed = new Set(),
    filtered = false
  } = {}
) {
  const render = (node, depth) =>
    `<li><details class="hierarchy-folder" data-folder="${esc(node.key)}" ${filtered || expanded.has(node.key) || (depth < 2 && !collapsed.has(node.key)) ? 'open' : ''}><summary id="folder-${encodeURIComponent(node.key)}" title="${esc(node.label)}">${esc(node.label)}</summary><ul>${node.children.map((child) => render(child, depth + 1)).join('')}${node.leaves.map((leaf) => `<li><button class="skill-row hierarchy-leaf ${selected === leaf.item.id ? 'selected' : ''}" data-action="select" data-id="${esc(leaf.item.id)}" data-tree-key="${esc(leaf.key)}" aria-pressed="${selected === leaf.item.id}" title="${esc(leaf.path)}"><span class="row-title">${esc(leaf.label)}</span><span class="row-meta">${esc(leaf.item.kind === 'skill' ? leaf.item.name : 'Instructions')}${!leaf.item.writable ? ' · Read-only' : ''}${(leaf.item.locations || []).length > 1 ? ' · Linked original' : ''}</span></button></li>`).join('')}</ul></details></li>`;
  return `<ul class="hierarchy" aria-label="File hierarchy">${nodes.map((node) => render(node, 0)).join('')}</ul>`;
}
