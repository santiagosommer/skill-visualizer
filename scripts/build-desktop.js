import { spawnSync } from 'node:child_process';
import {
  chmod, copyFile, lstat, mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile,
} from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appName = 'Skill Visualizer';
const executableName = 'SkillVisualizer';
const bundleIdentifier = 'local.skill-visualizer.desktop';
const appFiles = [
  'desktop/server.js',
  'server.js',
  'lib/store.js',
  'lib/adapters/discovery.js',
  'lib/adapters/filesystem.js',
  'lib/adapters/http.js',
  'lib/adapters/library-transactions.js',
  'lib/adapters/local-data.js',
  'lib/adapters/personal-library.js',
  'lib/adapters/plugin-location.js',
  'lib/adapters/source-roots.js',
  'lib/adapters/workspace.js',
  'lib/application/catalog.js',
  'lib/application/library.js',
  'lib/application/personal-library.js',
  'lib/domain/personal-library.js',
  'lib/domain/skills.js',
  'public/app.js',
  'public/hierarchy.js',
  'public/index.html',
  'public/render-content.js',
  'public/skill-search.js',
  'public/style.css',
];

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { ...options, encoding: 'utf8' });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const detail = result.stderr.trim() || result.stdout.trim() || `status ${result.status ?? result.signal}`;
    throw new Error(`${path.basename(command)} ${args[0]} failed: ${detail}`);
  }
  return result.stdout.trim();
}

async function sourceFile(root, relative) {
  const source = path.join(root, relative);
  if (!(await lstat(source)).isFile() || (await realpath(source)) !== source) {
    throw new Error(`Expected a regular project file without symlinks: ${relative}`);
  }
  return source;
}

async function fileStats(file) {
  try {
    return await lstat(file);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
    return undefined;
  }
}

async function ensureBuildDirectory(directory) {
  await mkdir(directory, { recursive: true });
  if (!(await lstat(directory)).isDirectory()) {
    throw new Error(`Expected a regular build directory at ${directory}.`);
  }
}

function nodeMinimumVersion(node, architecture) {
  const libraryInfo = run('/usr/bin/xcrun', ['otool', '-arch', architecture, '-L', node]);
  const dependencies = libraryInfo.split('\n').slice(1).map((line) =>
    line.trimStart().split(' (compatibility version ')[0]
  );
  const externalLibraries = dependencies.filter((file) =>
    !file.startsWith('/usr/lib/') && !file.startsWith('/System/Library/')
  );
  if (externalLibraries.length) {
    throw new Error('Use a standalone macOS Node.js download, such as one installed with nvm. ' +
      `This Node.js binary depends on external libraries: ${externalLibraries.join(', ')}`);
  }

  const buildInfo = run('/usr/bin/xcrun', ['vtool', '-arch', architecture, '-show-build', node]);
  const minimum = buildInfo.match(/^\s*(?:minos|version)\s+(\d+(?:\.\d+)+)$/m)?.[1];
  if (!minimum) throw new Error('Could not determine the minimum macOS version for the Node.js binary.');
  return Number.parseInt(minimum, 10) < 13 ? '13.0' : minimum;
}

async function copyNodeLicense(node, runtime) {
  const prefix = path.dirname(path.dirname(node));
  for (const license of [path.join(prefix, 'LICENSE'), path.join(prefix, 'share/doc/node/LICENSE')]) {
    const stats = await fileStats(license);
    if (!stats?.isFile() || stats.size > 1024 * 1024) continue;
    const notice = await readFile(license, 'utf8');
    if (!notice.startsWith('Node.js is licensed for use as follows:')) continue;
    await writeFile(path.join(runtime, 'LICENSE'), notice);
    return;
  }
  console.warn('Node.js license was not found in the runtime installation. Include the matching Node.js license before sharing the app.');
}

function infoPlist(version, minimum) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>${appName}</string>
  <key>CFBundleDisplayName</key><string>${appName}</string>
  <key>CFBundleExecutable</key><string>${executableName}</string>
  <key>CFBundleIdentifier</key><string>${bundleIdentifier}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>LSMinimumSystemVersion</key><string>${minimum}</string>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSExceptionDomains</key>
    <dict>
      <key>127.0.0.1</key>
      <dict><key>NSExceptionAllowsInsecureHTTPLoads</key><true/></dict>
    </dict>
  </dict>
</dict>
</plist>
`;
}

async function publishBundle(bundle, destination) {
  const installDirectory = path.join(path.dirname(destination), '.desktop-install');
  const previous = path.join(installDirectory, path.basename(destination));
  try {
    await mkdir(installDirectory);
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    throw new Error(`Another build is publishing, or a previous publish was interrupted. Check ${installDirectory}.`);
  }

  let keepPrevious = false;
  try {
    const existing = await fileStats(destination);
    if (existing) {
      const replacementError = new Error(`Refusing to replace an unrelated bundle at ${destination}.`);
      if (!existing.isDirectory()) throw replacementError;
      try {
        const plist = await sourceFile(destination, 'Contents/Info.plist');
        const identifier = run('/usr/bin/plutil', ['-extract', 'CFBundleIdentifier', 'raw', '-o', '-', plist]);
        if (identifier !== bundleIdentifier) throw replacementError;
      } catch {
        throw replacementError;
      }
      await rename(destination, previous);
      keepPrevious = true;
    }
    try {
      await rename(bundle, destination);
      keepPrevious = false;
    } catch (error) {
      if (keepPrevious) {
        try {
          await rename(previous, destination);
          keepPrevious = false;
        } catch {
          throw new Error(`Could not install the bundle: ${error.message}. The previous build is still at ${previous}.`);
        }
      }
      throw error;
    }
  } finally {
    if (!keepPrevious) await rm(installDirectory, { recursive: true, force: true });
  }
}

async function build() {
  const architecture = { arm64: 'arm64', x64: 'x86_64' }[process.arch];
  if (process.platform !== 'darwin' || !architecture || Number.parseInt(process.versions.node, 10) < 22) {
    throw new Error('Building the desktop app requires macOS and Node.js 22 or later on Apple silicon or Intel.');
  }

  const root = await realpath(fileURLToPath(new URL('../', import.meta.url)));
  const node = await realpath(process.execPath);
  const minimum = nodeMinimumVersion(node, architecture);
  const launcher = await sourceFile(root, 'desktop/main.swift');
  const { version } = JSON.parse(await readFile(await sourceFile(root, 'package.json'), 'utf8'));
  if (typeof version !== 'string' || !/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error('package.json must define a numeric major.minor.patch version for the macOS bundle.');
  }

  const output = path.join(root, 'dist');
  const swiftCache = path.join(output, '.swift-module-cache');
  await ensureBuildDirectory(output);
  await ensureBuildDirectory(swiftCache);

  const appBundleName = `${appName}.app`;
  const destination = path.join(output, appBundleName);
  const staging = await mkdtemp(path.join(output, '.desktop-build-'));
  try {
    const bundle = path.join(staging, appBundleName);
    const contents = path.join(bundle, 'Contents');
    const macOS = path.join(contents, 'MacOS');
    const resources = path.join(contents, 'Resources');
    const runtime = path.join(resources, 'runtime');
    const application = path.join(resources, 'app');
    const bundledNode = path.join(runtime, 'node');
    await mkdir(macOS, { recursive: true });
    await mkdir(runtime, { recursive: true });

    for (const relative of appFiles) {
      const target = path.join(application, relative);
      await mkdir(path.dirname(target), { recursive: true });
      await copyFile(await sourceFile(root, relative), target);
    }
    await writeFile(path.join(application, 'package.json'), '{"type":"module"}\n');
    await writeFile(path.join(contents, 'Info.plist'), infoPlist(version, minimum));
    await copyFile(node, bundledNode);
    await chmod(bundledNode, 0o755);
    await copyNodeLicense(node, runtime);

    run('/usr/bin/xcrun', [
      'swiftc', '-O', '-target', `${architecture}-apple-macosx${minimum}`,
      '-module-cache-path', swiftCache,
      '-framework', 'AppKit', '-framework', 'WebKit', launcher,
      '-o', path.join(macOS, executableName),
    ]);
    run('/usr/bin/codesign', ['--force', '--sign', '-', bundledNode]);
    const bundledVersion = run(bundledNode, ['--version'], { cwd: runtime, env: {} });
    if (bundledVersion !== process.version) throw new Error('The bundled Node.js version does not match the build runtime.');
    run('/usr/bin/codesign', ['--force', '--sign', '-', bundle]);
    run('/usr/bin/codesign', ['--verify', '--deep', '--strict', bundle]);

    await publishBundle(bundle, destination);
    console.log(`Built ${destination}`);
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}

try {
  await build();
} catch (error) {
  console.error(`Desktop build failed: ${error.message}`);
  process.exitCode = 1;
}
