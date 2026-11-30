import test from 'node:test';
import assert from 'node:assert/strict';
import { markdown, diff } from '../public/render-content.js';

test('Markdown escapes HTML and does not turn executable URLs into links', () => {
  const html = markdown(
    '---\nname: <script>alert(1)</script>\n---\n# Heading\n\n<img src=x onerror=alert(1)>\n\n[bad](javascript:alert) [safe](https://example.com)'
  );
  assert.ok(!html.includes('<script>'));
  assert.ok(!html.includes('<img'));
  assert.ok(!html.includes('href="javascript:'));
  assert.match(html, /&lt;img/);
  assert.match(
    html,
    /href="https:\/\/example.com" target="_blank" rel="noopener noreferrer"/
  );
});

test('review differences escape user content and distinguish removed and added lines', () => {
  const html = diff(
    'keep\n<script>old</script>\nend',
    'keep\n<img src=x>\nend'
  );
  assert.match(html, /diff-line remove">− &lt;script&gt;old&lt;\/script&gt;/);
  assert.match(html, /diff-line add">\+ &lt;img src=x&gt;/);
  assert.ok(!html.includes('<script>'));
  assert.ok(!html.includes('<img'));
});
