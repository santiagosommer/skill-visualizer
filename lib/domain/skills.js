export const MAX_TEXT = 2 * 1024 * 1024;
export const fail = (message, status = 400, code) =>
  Object.assign(new Error(message), { status, code });
const byteLength = (value) => new TextEncoder().encode(value).length;

const parseScalar = (value) => {
  const trimmed = value.trim();
  if (trimmed.startsWith('"')) {
    try {
      return JSON.parse(trimmed);
    } catch {}
  }
  return trimmed.replace(/^'(.*)'$/, '$1').replace(/''/g, "'");
};

export function frontmatter(content, fallback) {
  const match = content.match(/^---\s*\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/);
  const result = { name: fallback, description: '' };
  if (!match) return result;
  const lines = match[1].split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    const field = lines[index].match(/^(name|description):\s*(.*)$/);
    if (!field) continue;
    let value = field[2];
    if (/^[>|][-+]?\s*$/.test(value)) {
      const parts = [];
      while (index + 1 < lines.length && /^(\s+|$)/.test(lines[index + 1]))
        parts.push(lines[++index].trim());
      value = parts.join(field[2].startsWith('>') ? ' ' : '\n');
    } else value = parseScalar(value);
    if (value) result[field[1]] = value;
  }
  return result;
}

const tokens = (value) =>
  new Set(
    value
      .toLocaleLowerCase()
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .match(/[\p{L}\p{N}]{3,}/gu) || []
  );
function similarities(item, items) {
  if (item.kind !== 'skill') return [];
  const a = tokens(
    `${item.name} ${item.description} ${item.content.slice(0, 6000)}`
  );
  return items
    .filter((other) => other.kind === 'skill' && other.id !== item.id)
    .map((other) => {
      if (other.hash === item.hash)
        return {
          id: other.id,
          name: other.name,
          reason:
            'Identical SKILL.md content; also review the supporting files.',
          score: 1
        };
      const b = tokens(
        `${other.name} ${other.description} ${other.content.slice(0, 6000)}`
      );
      const overlap = [...a].filter((token) => b.has(token)).length;
      const score = overlap / Math.max(1, new Set([...a, ...b]).size);
      return {
        id: other.id,
        name: other.name,
        reason:
          other.name === item.name
            ? 'Same name, different content.'
            : 'Matching words in the name, description, and instructions.',
        score: other.name === item.name ? Math.max(0.7, score) : score
      };
    })
    .filter((other) => other.score >= 0.2)
    .sort((a, b) => b.score - a.score)
    .slice(0, 10);
}

export { similarities };

export function validateContent(content) {
  if (
    typeof content !== 'string' ||
    byteLength(content) > MAX_TEXT ||
    content.includes('\0')
  ) {
    throw fail('Content is invalid or too large.');
  }
}

export function skillContent({ name, description, body }) {
  if (
    typeof description !== 'string' ||
    !description.trim() ||
    description.length > 4000 ||
    typeof body !== 'string' ||
    !body.trim() ||
    byteLength(body) > MAX_TEXT - 5000
  ) {
    throw fail('Add a description and instructions for the skill.');
  }
  return `---\nname: ${name}\ndescription: ${JSON.stringify(description.trim())}\n---\n\n${body.trim()}\n`;
}

export function validateDestination(name, target) {
  if (
    typeof name !== 'string' ||
    !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name) ||
    name.length > 64
  ) {
    throw fail(
      'Use a name of up to 64 characters with lowercase letters, numbers, and hyphens.'
    );
  }
  if (!['shared', 'codex', 'claude'].includes(target))
    throw fail('Invalid destination.');
}

export function copyContent(content, name, description) {
  const front = content.match(/^---\s*\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/);
  if (!front)
    return `---\nname: ${name}\ndescription: ${JSON.stringify(description || 'Personal copy')}\n---\n\n${content}`;
  const fields = /^name:/m.test(front[1])
    ? front[1].replace(/^name:.*$/m, `name: ${name}`)
    : `name: ${name}\n${front[1]}`;
  return content.replace(front[0], `---\n${fields}\n---\n`);
}

export function updatedMetadata(previous, { category, tags, favorite }) {
  if (
    category !== undefined &&
    (typeof category !== 'string' || category.length > 100)
  )
    throw fail('Invalid category.');
  if (
    tags !== undefined &&
    (!Array.isArray(tags) ||
      tags.length > 30 ||
      tags.some((tag) => typeof tag !== 'string' || tag.length > 80))
  )
    throw fail('Invalid tags.');
  if (favorite !== undefined && typeof favorite !== 'boolean')
    throw fail('Invalid favorite value.');
  return {
    ...previous,
    category: category ?? previous.category ?? '',
    tags:
      tags === undefined
        ? previous.tags || []
        : [...new Set(tags.map((tag) => tag.trim()).filter(Boolean))],
    favorite: favorite ?? previous.favorite ?? false
  };
}

export function sourceAccess({
  file,
  real,
  source,
  withinProject,
  knownPersonal
}) {
  const managed =
    /(?:^|\/)\.system(?:\/|$)|(?:^|\/)synced(?:\/|$)|\/\.(?:codex|claude|kiro)\/plugins\//i.test(
      real
    ) || /(?:^|\/)\.system(?:\/|$)|(?:^|\/)synced(?:\/|$)/i.test(file);
  const external =
    source.scope === 'project' && !withinProject && !knownPersonal;
  return {
    writable: source.writable && !managed && !external,
    scope: managed && source.scope !== 'plugin' ? 'system' : source.scope,
    external
  };
}
