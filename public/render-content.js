export const esc = (value) =>
  String(value ?? '').replace(
    /[&<>"']/g,
    (char) =>
      ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[
        char
      ]
  );

export function markdown(text) {
  let front = '';
  let content = String(text || '');
  const match = content.match(/^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/);
  if (match) {
    front = `<details class="frontmatter"><summary>View skill metadata</summary><pre><code>${esc(match[1])}</code></pre></details>`;
    content = content.slice(match[0].length);
  }
  const inline = (value) => {
    const stash = [];
    let out = esc(value).replace(/`([^`]+)`/g, (_, code) => {
      stash.push(`<code>${code}</code>`);
      return `\u0000${stash.length - 1}\u0000`;
    });
    out = out.replace(/\[([^\]]+)\]\(([^\s)]+)\)/g, (_, label, href) =>
      /^https?:\/\//i.test(href)
        ? `<a href="${href}" target="_blank" rel="noopener noreferrer">${label}</a>`
        : `${label} <code>${href}</code>`
    );
    out = out
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/\*([^*]+)\*/g, '<em>$1</em>');
    return out.replace(
      /\u0000(\d+)\u0000/g,
      (_, index) => stash[Number(index)]
    );
  };
  const lines = content.split('\n');
  const blocks = [];
  let paragraph = [],
    code = null,
    list = null;
  const flush = () => {
    if (paragraph.length) {
      blocks.push(`<p>${inline(paragraph.join(' '))}</p>`);
      paragraph = [];
    }
    if (list) {
      blocks.push(
        `<${list.type}>${list.items.map((item) => `<li>${inline(item)}</li>`).join('')}</${list.type}>`
      );
      list = null;
    }
  };
  for (const line of lines) {
    if (/^\s*```/.test(line)) {
      if (code !== null) {
        blocks.push(`<pre><code>${esc(code.join('\n'))}</code></pre>`);
        code = null;
      } else {
        flush();
        code = [];
      }
      continue;
    }
    if (code !== null) {
      code.push(line);
      continue;
    }
    const heading = line.match(/^(#{1,6})\s+(.+)/);
    const bullet = line.match(/^\s*(?:[-*+]\s+|\d+[.)]\s+)(.+)/);
    if (heading) {
      flush();
      const level = Math.min(heading[1].length, 3);
      blocks.push(`<h${level}>${inline(heading[2])}</h${level}>`);
    } else if (/^\s*(---+|\*\*\*+)\s*$/.test(line)) {
      flush();
      blocks.push('<hr>');
    } else if (/^>\s?/.test(line)) {
      flush();
      blocks.push(
        `<blockquote>${inline(line.replace(/^>\s?/, ''))}</blockquote>`
      );
    } else if (bullet) {
      const type = /^\s*\d/.test(line) ? 'ol' : 'ul';
      if (paragraph.length || (list && list.type !== type)) flush();
      list ||= { type, items: [] };
      list.items.push(bullet[1]);
    } else if (!line.trim()) flush();
    else {
      if (list) flush();
      paragraph.push(line);
    }
  }
  flush();
  if (code !== null)
    blocks.push(`<pre><code>${esc(code.join('\n'))}</code></pre>`);
  return `${front}${blocks.join('') || '<p class="muted">This file is empty.</p>'}`;
}

export function diff(oldText, newText) {
  const before = oldText.split('\n'),
    after = newText.split('\n');
  let prefix = 0,
    suffix = 0;
  while (
    prefix < before.length &&
    prefix < after.length &&
    before[prefix] === after[prefix]
  )
    prefix++;
  while (
    suffix < before.length - prefix &&
    suffix < after.length - prefix &&
    before[before.length - 1 - suffix] === after[after.length - 1 - suffix]
  )
    suffix++;
  const lines = [];
  const add = (type, value) =>
    lines.push(
      `<span class="diff-line ${type}">${type === 'add' ? '+ ' : type === 'remove' ? '− ' : '  '}${esc(value)}</span>`
    );
  if (prefix > 3)
    add(
      'same',
      `… ${prefix - 3} unchanged ${prefix - 3 === 1 ? 'line' : 'lines'}`
    );
  before
    .slice(Math.max(0, prefix - 3), prefix)
    .forEach((line) => add('same', line));
  before
    .slice(prefix, before.length - suffix)
    .forEach((line) => add('remove', line));
  after
    .slice(prefix, after.length - suffix)
    .forEach((line) => add('add', line));
  after
    .slice(after.length - suffix, after.length - suffix + 3)
    .forEach((line) => add('same', line));
  if (suffix > 3)
    add(
      'same',
      `… ${suffix - 3} unchanged ${suffix - 3 === 1 ? 'line' : 'lines'}`
    );
  return `<div class="diff-legend"><span>− Previous version</span><span>+ Proposed version</span></div><div class="diff">${lines.join('') || '<span class="diff-line same">No changes.</span>'}</div>`;
}
