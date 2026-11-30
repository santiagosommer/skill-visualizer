import fs from 'node:fs/promises';
import path from 'node:path';
import { createHash, randomUUID } from 'node:crypto';
import { fail, MAX_TEXT } from '../domain/skills.js';

const ignored = new Set([
  '.git',
  'node_modules',
  '.next',
  'dist',
  'build',
  '.venv',
  'venv',
  '.cache',
  'coverage'
]);
const digest = (value) => createHash('sha256').update(value).digest('hex');
const inside = (base, target) =>
  target === base || target.startsWith(base + path.sep);
const identifier = (value) => digest(value).slice(0, 24);
const exists = async (file) => {
  try {
    await fs.lstat(file);
    return true;
  } catch (error) {
    if (error.code === 'ENOENT') return false;
    throw error;
  }
};
const jsonRead = async (file, fallback) => {
  try {
    return JSON.parse(await fs.readFile(file, 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT') return fallback;
    throw fail(`Could not read the data file: ${path.basename(file)}.`, 500);
  }
};
async function readText(file) {
  const stat = await fs.stat(file);
  if (!stat.isFile() || stat.size > MAX_TEXT)
    throw fail('The file is not editable text or exceeds 2 MB.', 413);
  const buffer = await fs.readFile(file);
  if (buffer.includes(0))
    throw fail('This binary file cannot be edited as text.', 415);
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(buffer);
  } catch {
    throw fail('The file does not contain valid UTF-8 text.', 415);
  }
}

async function atomicWrite(file, content, mode = 0o600) {
  await fs.mkdir(path.dirname(file), { recursive: true });
  const temporary = path.join(
    path.dirname(file),
    `.skill-visualizer-${randomUUID()}.tmp`
  );
  try {
    await fs.writeFile(temporary, content, { flag: 'wx', mode });
    await fs.rename(temporary, file);
  } finally {
    await fs.rm(temporary, { force: true });
  }
}

export {
  ignored,
  digest,
  inside,
  identifier,
  exists,
  jsonRead,
  readText,
  atomicWrite
};
