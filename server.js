import http from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import os from 'node:os';
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { createStore } from './lib/store.js';

const root = path.dirname(fileURLToPath(import.meta.url));
const mime = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.svg': 'image/svg+xml' };

function json(res, status, data) {
  res.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify(data));
}

async function body(req) {
  if (!req.headers['content-type']?.startsWith('application/json')) {
    throw Object.assign(new Error('Send the data as JSON.'), { status: 415 });
  }
  let size = 0;
  const parts = [];
  for await (const part of req) {
    size += part.length;
    if (size > 2 * 1024 * 1024) throw Object.assign(new Error('The content exceeds the 2 MB limit.'), { status: 413 });
    parts.push(part);
  }
  let data;
  try { data = JSON.parse(Buffer.concat(parts).toString('utf8')); }
  catch { throw Object.assign(new Error('The JSON is invalid.'), { status: 400 }); }
  if (!data || Array.isArray(data) || typeof data !== 'object') throw Object.assign(new Error('Expected a JSON object.'), { status: 400 });
  return data;
}

export async function createApp(options = {}) {
  const homeDir = options.homeDir ?? process.env.SKILL_VISUALIZER_HOME ?? os.homedir();
  const dataDir = options.dataDir ?? process.env.SKILL_VISUALIZER_DATA ?? path.join(root, '.data');
  const store = options.store ?? await createStore({ homeDir, dataDir });
  const token = randomBytes(32).toString('hex');
  const mutations = {
    '/api/save': 'saveFile', '/api/metadata': 'metadata', '/api/create-skill': 'createSkill',
    '/api/copy-skill': 'copySkill', '/api/retire': 'retireSkill', '/api/restore-skill': 'restoreSkill',
    '/api/restore-file': 'restoreFile', '/api/projects': 'addProject', '/api/create-instruction': 'createInstruction'
  };
  return http.createServer(async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.setHeader('X-Content-Type-Options', 'nosniff');
    res.setHeader('Referrer-Policy', 'no-referrer');
    res.setHeader('X-Frame-Options', 'DENY');
    res.setHeader('Content-Security-Policy', "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'");
    try {
      const port = req.socket.localPort;
      const allowedHosts = [`127.0.0.1:${port}`, `localhost:${port}`];
      if (!allowedHosts.includes(req.headers.host)) return json(res, 403, { error: 'Host not allowed.' });
      const origin = `http://${req.headers.host}`;
      if ((req.headers.origin && req.headers.origin !== origin) || req.headers['sec-fetch-site'] === 'cross-site') {
        return json(res, 403, { error: 'The app only accepts requests from its own local page.' });
      }
      const url = new URL(req.url, origin);
      if (req.method === 'GET' && url.pathname === '/api/session') return json(res, 200, { token });
      if (req.method === 'GET' && url.pathname.startsWith('/api/')) {
        const id = url.searchParams.get('id');
        const file = url.searchParams.get('file') ?? 'SKILL.md';
        if (url.pathname === '/api/overview') return json(res, 200, await store.overview());
        if (url.pathname === '/api/detail') return json(res, 200, await store.detail(id));
        if (url.pathname === '/api/file') return json(res, 200, await store.readFile(id, file));
        if (url.pathname === '/api/history') return json(res, 200, await store.history(id, file));
        return json(res, 404, { error: 'Route not found.' });
      }
      if (req.method === 'POST' && mutations[url.pathname]) {
        const supplied = Buffer.from(String(req.headers['x-session-token'] ?? ''));
        const expected = Buffer.from(token);
        if (supplied.length !== expected.length || !timingSafeEqual(supplied, expected)) return json(res, 403, { error: 'The session changed. Reload the page before saving.' });
        return json(res, 200, await store[mutations[url.pathname]](await body(req)));
      }
      if (req.method !== 'GET' && req.method !== 'HEAD') return json(res, 405, { error: 'Method not allowed.' });
      const relative = url.pathname === '/' ? 'index.html' : decodeURIComponent(url.pathname.slice(1));
      if (!/^[a-zA-Z0-9_./-]+$/.test(relative) || relative.split('/').some(p => p.startsWith('.'))) return json(res, 404, { error: 'File not found.' });
      const fullPath = path.resolve(root, 'public', relative);
      if (!fullPath.startsWith(path.join(root, 'public') + path.sep) || !mime[path.extname(fullPath)]) return json(res, 404, { error: 'File not found.' });
      const content = await readFile(fullPath);
      res.writeHead(200, { 'Content-Type': mime[path.extname(fullPath)] });
      res.end(req.method === 'HEAD' ? undefined : content);
    } catch (error) {
      const status = error.status ?? (error.code === 'ENOENT' ? 404 : error instanceof URIError ? 400 : 500);
      json(res, status, { error: status === 500 ? 'Could not complete the operation. Check permissions and try again.' : error.message, code: error.code, ...(error.current ? { current: error.current } : {}) });
    }
  });
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const port = Number(process.env.PORT ?? 4317);
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('PORT must be a port number between 1 and 65535.');
  const app = await createApp();
  app.on('error', error => {
    process.stderr.write(error.code === 'EADDRINUSE' ? `Port ${port} is in use. Use PORT=4318 npm start.\n` : `${error.message}\n`);
    process.exitCode = 1;
  });
  app.listen(port, '127.0.0.1', () => process.stdout.write(`Skill Visualizer · http://127.0.0.1:${port}\n`));
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => app.close(() => process.exit(0)));
}
