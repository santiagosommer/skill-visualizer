import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm, stat } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

test('desktop starts on a private loopback port and stops when its window process exits', { timeout: 10000 }, async (t) => {
  const home = await mkdtemp(path.join(os.tmpdir(), 'skill-visualizer-desktop-'));
  const env = { ...process.env, SKILL_VISUALIZER_HOME: home };
  delete env.SKILL_VISUALIZER_DATA;
  const child = spawn(process.execPath, [fileURLToPath(new URL('../desktop/server.js', import.meta.url))], { env });
  const closed = once(child, 'close');
  t.after(async () => {
    child.kill();
    await closed;
    await rm(home, { recursive: true, force: true });
  });
  const lines = createInterface({ input: child.stdout });
  const [url] = await Promise.race([once(lines, 'line'), closed.then(() => { throw new Error('Desktop server exited before startup'); })]);
  assert.match(url, /^http:\/\/127\.0\.0\.1:\d+\/$/);
  assert.equal((await fetch(url)).status, 200);
  assert.equal((await stat(path.join(home, 'Library', 'Application Support', 'Skill Visualizer'))).isDirectory(), true);
  child.stdin.end();
  assert.deepEqual(await closed, [0, null]);
  await assert.rejects(fetch(url));
});
