import os from 'node:os';
import path from 'node:path';
import { createApp } from '../server.js';

const homeDir = process.env.SKILL_VISUALIZER_HOME ?? os.homedir();
const dataDir = process.env.SKILL_VISUALIZER_DATA ??
  path.join(homeDir, 'Library', 'Application Support', 'Skill Visualizer');

const server = await createApp({ homeDir, dataDir });
server.listen(0, '127.0.0.1', () => {
  process.stdout.write(`http://127.0.0.1:${server.address().port}/\n`);
});

function stop() {
  process.stdin.destroy();
  server.close();
}

process.stdin.once('end', stop);
process.stdin.resume();
process.once('SIGTERM', stop);
process.once('SIGINT', stop);
