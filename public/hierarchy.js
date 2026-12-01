import { esc } from './render-content.js';

export function buildHierarchy(
  items,
  projects,
  { section, projectId = '', pluginFiles = new Map() } = {}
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
      if (
        section === 'personal' &&
        (item.kind !== 'skill' || occurrence.scope !== 'personal')
      )
        continue;
      if (section === 'instructions' && item.kind === 'skill') continue;
      let rootKey = project ? `project:${project.id}` : 'global';
      let rootLabel = project?.name || 'Global instructions';
      if (!project && occurrence.scope === 'project') continue;
      const location = (
        section === 'plugins' && item.plugin ? item.path : occurrence.path
      ).replaceAll('\\', '/');
      let base = project?.path.replaceAll('\\', '/').replace(/\/$/, '');
      if (section === 'plugins') {
        if (item.plugin) {
          base = item.plugin.path.replaceAll('\\', '/');
          rootKey = `plugin:${item.plugin.id}`;
          rootLabel = `${item.plugin.name} · ${item.plugin.client}${item.plugin.version ? ` · ${item.plugin.version}` : ''}`;
        } else {
          const marker = location.match(/\/(\.(?:codex|claude)\/skills)\//);
          base = marker
            ? location.slice(0, marker.index + marker[0].length - 1)
            : location.slice(0, location.lastIndexOf('/'));
          rootKey = `system:${base}:${item.appProvided ? 'app' : 'other'}`;
          rootLabel = `${item.appProvided ? 'App-provided skills' : 'Managed skills'} · ${marker ? `~/${marker[1]}` : item.source}`;
        }
      }
      if (section === 'personal') {
        const marker = location.match(
          /\/(\.(?:agents|codex|claude|kiro)\/skills)\//
        );
        if (occurrence.root) {
          base = occurrence.root;
          rootKey = `personal:${base}`;
          rootLabel = base;
        } else if (marker) {
          base = location.slice(0, marker.index + marker[0].length - 1);
          rootKey = `personal:${base}`;
          rootLabel = `~/${marker[1]}`;
        } else {
          base = location.slice(0, location.lastIndexOf('/'));
          rootKey = `personal:${base}`;
          rootLabel = base;
        }
      }
      if (base && !location.startsWith(base + '/')) continue;
      const relative = base
        ? location.slice(base.length + 1)
        : location.split('/').slice(-2).join('/');
      const parts = relative.split('/').filter(Boolean);
      if (!roots.has(rootKey)) roots.set(rootKey, folder(rootKey, rootLabel));
      const root = roots.get(rootKey);
      if (section === 'plugins' && item.plugin) root.pluginItem = item;
      let parent = root;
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
  for (const root of roots.values()) {
    if (!root.pluginItem) continue;
    const loaded = pluginFiles.get(root.key);
    root.pending = loaded?.pending;
    root.error = loaded?.error;
    if (!loaded?.files) continue;
    root.children.clear();
    root.leaves = [];
    for (const file of loaded.files) {
      const parts = file.path.replaceAll('\\', '/').split('/');
      let parent = root;
      for (const part of parts.slice(0, -1)) {
        const key = `${parent.key}/${part}`;
        if (!parent.children.has(key))
          parent.children.set(key, folder(key, part));
        parent = parent.children.get(key);
      }
      parent.leaves.push({
        key: `${root.key}:${file.path}`,
        item: root.pluginItem,
        path: `${root.pluginItem.plugin.path}/${file.path}`,
        label: parts.at(-1),
        file: file.path,
        pluginFile: true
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
    filtered = false,
    expandAll = false,
    collapseAll = false
  } = {}
) {
  const render = (node) => {
    const pluginId = node.pluginItem?.id;
    const open =
      expanded.has(node.key) ||
      (expandAll && !collapsed.has(node.key)) ||
      (filtered && !collapseAll && !collapsed.has(node.key));
    return `<li><details class="hierarchy-folder" data-folder="${esc(node.key)}" ${pluginId ? `data-plugin-id="${esc(pluginId)}"` : ''} ${open ? 'open' : ''}><summary id="folder-${encodeURIComponent(node.key)}" title="${esc(node.label)}">${esc(node.label)}${node.pluginItem ? `<span class="hierarchy-origin">${node.pluginItem.appProvided ? "App-provided" : "Custom & third-party"}</span>` : ''}</summary>${node.pending ? '<p class="field-help">Loading plugin files…</p>' : ''}${node.error ? `<p class="notice error">${esc(node.error)} <button data-action="load-plugin" data-id="${esc(pluginId)}" data-root="${esc(node.key)}">Retry</button></p>` : ''}<ul>${node.children.map(render).join('')}${node.leaves.map((leaf) => `<li><button class="skill-row hierarchy-leaf ${!leaf.pluginFile && selected === leaf.item.id ? 'selected' : ''}" data-action="${leaf.pluginFile ? 'plugin-file' : 'select'}" data-id="${esc(leaf.item.id)}" ${leaf.pluginFile ? `data-file="${esc(leaf.file)}"` : ''} data-tree-key="${esc(leaf.key)}" aria-pressed="${!leaf.pluginFile && selected === leaf.item.id}" title="${esc(leaf.path)}"><span class="row-title">${esc(leaf.label)}</span><span class="row-meta">${esc(leaf.pluginFile ? 'Read-only' : leaf.item.kind === 'skill' ? leaf.item.name : 'Instructions')}${!leaf.pluginFile && !leaf.item.writable ? leaf.item.library?.status === 'pending' ? ' · Pending registration' : ' · Read-only' : ''}${!leaf.pluginFile && (leaf.item.locations || []).length > 1 ? ' · Linked original' : ''}</span></button></li>`).join('')}</ul></details></li>`;
  };
  return `<ul class="hierarchy" aria-label="File hierarchy">${nodes.map(render).join('')}</ul>`;
}
