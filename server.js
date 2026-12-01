import { fileURLToPath } from 'node:url';
import path from 'node:path';
import os from 'node:os';
import { createStore } from './lib/store.js';
import { createHttpServer } from './lib/adapters/http.js';

const root = path.dirname(fileURLToPath(import.meta.url));

export async function createApp(options = {}) {
  const homeDir =
    options.homeDir ?? process.env.SKILL_VISUALIZER_HOME ?? os.homedir();
  const dataDir =
    options.dataDir ??
    process.env.SKILL_VISUALIZER_DATA ??
    path.join(root, '.data');
  const library = options.store ?? (await createStore({ homeDir, dataDir }));
  return createHttpServer({ library, publicDir: path.join(root, 'public'), demo: options.demo });
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  const port = Number(process.env.PORT ?? 4317);
  if (!Number.isInteger(port) || port < 1 || port > 65535)
    throw new Error('PORT must be a port number between 1 and 65535.');
  const app = await createApp();
  app.on('error', (error) => {
    process.stderr.write(
      error.code === 'EADDRINUSE'
        ? `Port ${port} is in use. Use PORT=4318 npm start.\n`
        : `${error.message}\n`
    );
    process.exitCode = 1;
  });
  app.listen(port, '127.0.0.1', () =>
    process.stdout.write(`Skill Visualizer · http://127.0.0.1:${port}\n`)
  );
  for (const signal of ['SIGINT', 'SIGTERM'])
    process.on(signal, () => app.close(() => process.exit(0)));
}
