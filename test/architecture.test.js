import test from 'node:test';
import assert from 'node:assert/strict';
import { readdir, readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const lib = fileURLToPath(new URL('../lib/', import.meta.url));

async function sourceFiles(directory) {
  const entries = await readdir(directory, { withFileTypes: true });
  const files = await Promise.all(
    entries.map((entry) => {
      const file = path.join(directory, entry.name);
      return entry.isDirectory()
        ? sourceFiles(file)
        : file.endsWith('.js')
          ? [file]
          : [];
    })
  );
  return files.flat();
}

test('application and domain depend inward without infrastructure or Node imports', async () => {
  for (const layer of ['application', 'domain']) {
    const allowed = layer === 'domain' ? ['domain'] : ['domain', 'application'];
    for (const file of await sourceFiles(path.join(lib, layer))) {
      const source = await readFile(file, 'utf8');
      assert.doesNotMatch(
        source,
        /\bimport\s*\(/,
        `${file} must use explicit dependencies`
      );
      for (const match of source.matchAll(/\bfrom\s+['"]([^'"]+)['"]/g)) {
        const dependency = match[1];
        assert.ok(
          dependency.startsWith('.'),
          `${file} imports ${dependency}; inject effects through a port`
        );
        const target = path.resolve(path.dirname(file), dependency);
        assert.ok(
          allowed.some((name) =>
            target.startsWith(path.join(lib, name) + path.sep)
          ),
          `${file} imports an outer layer: ${dependency}`
        );
      }
    }
  }
});
