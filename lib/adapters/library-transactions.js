import fs from 'node:fs/promises';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { atomicWrite, digest } from './filesystem.js';
import { fail } from '../domain/skills.js';

export const changed = (message = 'Files changed after review. Review the operation again.') =>
  fail(message, 409, 'STALE_REVIEW');

export async function entry(file) {
  try {
    const stat = await fs.lstat(file, { bigint: true });
    return {
      identity: [stat.dev, stat.ino, stat.birthtimeNs].map(String).join(':'),
      type: stat.isSymbolicLink() ? 'link' : stat.isDirectory() ? 'directory' : stat.isFile() ? 'file' : 'other',
      ...(stat.isSymbolicLink() ? { target: await fs.readlink(file) } : {}),
      device: String(stat.dev),
      stamp: [stat.size, stat.mtimeNs, stat.ctimeNs].map(String).join(':')
    };
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    throw error;
  }
}

export function sameEntry(a, b) {
  return a === b || (!!a && !!b && a.type === b.type &&
    a.identity === b.identity && a.target === b.target);
}

export async function physicalDirectory(directory, expected) {
  const info = await entry(directory);
  if (info?.type !== 'directory' || await fs.realpath(directory) !== directory ||
    (expected && !sameEntry(info, expected))) throw changed(`The folder changed or is a symbolic link: ${directory}`);
  return info;
}

function temporary(file) {
  return path.join(path.dirname(file), `.skill-visualizer-${randomUUID()}.tmp`);
}

async function folderVersion(folder) {
  const pending = [''];
  const listed = [];
  while (pending.length) {
    const directory = pending.pop();
    for (const name of (await fs.readdir(path.join(folder, directory))).sort()) {
      const relative = path.join(directory, name);
      const item = await entry(path.join(folder, relative));
      if (!item) throw changed();
      listed.push([relative, item.identity, item.stamp, item.target]);
      if (item.type === 'directory') pending.push(relative);
    }
  }
  return digest(JSON.stringify(listed));
}

const blocked = (file) =>
  fail(`Recovery paused because this path changed: ${file}. Restore the reviewed location and restart the app.`, 409, 'RECOVERY_BLOCKED');

export async function moveWithoutReplacing(from, to, info) {
  if (!sameEntry(await entry(from), info) || await entry(to)) throw changed();
  if (info.type === 'directory') await fs.mkdir(to);
  else await fs.writeFile(to, '', { flag: 'wx', mode: 0o600 });
  const reserved = await entry(to);
  try {
    if (!sameEntry(await entry(to), reserved) || !sameEntry(await entry(from), info)) throw changed();
    await fs.rename(from, to);
  } catch (error) {
    if (sameEntry(await entry(to), reserved)) {
      if (info.type === 'directory') await fs.rmdir(to);
      else await fs.unlink(to);
    }
    throw error;
  }
}

export function createLibraryTransactions(dataDir, checkpoint = async () => {}, inspectTree) {
  const journalFile = path.join(dataDir, 'library-operation.json');
  const lockFile = path.join(dataDir, 'library-operation.lock');
  const recoveryError = (file = journalFile) => blocked(file);

  function running(pid) {
    if (!Number.isInteger(pid) || pid <= 0) return true;
    try {
      process.kill(pid, 0);
      return true;
    } catch (error) {
      return error.code !== 'ESRCH';
    }
  }

  async function lock() {
    const live = () => fail('Another app process is working in this app data folder. Close it, then reopen this app.', 409, 'LIBRARY_BUSY');
    const candidate = temporary(lockFile);
    await fs.writeFile(candidate, String(process.pid), { flag: 'wx', mode: 0o600 });
    try {
      try {
        await fs.link(candidate, lockFile);
      } catch (error) {
        if (error.code !== 'EEXIST') throw error;
        const old = await entry(lockFile);
        if (old?.type !== 'file' || running(Number(await fs.readFile(lockFile, 'utf8')))) throw live();
        if (!sameEntry(await entry(lockFile), old)) throw live();
        await fs.unlink(lockFile);
        try {
          await fs.link(candidate, lockFile);
        } catch (failure) {
          if (failure.code === 'EEXIST') throw live();
          throw failure;
        }
      }
    } finally {
      await fs.unlink(candidate);
    }
    const owned = await entry(lockFile);
    return async () => {
      if (sameEntry(await entry(lockFile), owned)) await fs.unlink(lockFile);
    };
  }

  async function persist(journal) {
    await atomicWrite(journalFile, JSON.stringify(journal));
  }

  async function touchParents(step) {
    for (const [directory, identity] of Object.entries(step.parents))
      await physicalDirectory(directory, identity);
  }

  async function prepare(step, journal, index) {
    const file = step.file ?? step.to;
    const directories = [path.dirname(file), ...(step.from ? [path.dirname(step.from)] : [])];
    step.parents = {};
    for (const directory of directories)
      step.parents[directory] = await physicalDirectory(directory);
    if (step.parent && !sameEntry(step.parents[path.dirname(file)], step.parent)) throw changed();
    const current = await entry(file);
    if (!sameEntry(current, step.before ?? null) ||
      (step.before?.type === 'file' && current.stamp !== step.before.stamp)) throw changed();
    if (step.kind === 'move') {
      if (step.reviewedSource && !sameEntry(step.parents[path.dirname(step.from)], step.reviewedSource.parent)) throw changed();
      const source = await entry(step.from);
      if (!sameEntry(source, step.source)) throw changed();
      if (step.parents[path.dirname(file)].device !== source.device)
        throw fail('The folders are on different volumes. Choose a destination on the same volume.', 409, 'CROSS_VOLUME');
    }
    if (['link', 'unlink', 'manifest', 'install'].includes(step.kind))
      step.stage = temporary(file);
    if (step.kind === 'manifest' && current) step.backup = temporary(file);
    journal.steps[index] = step;
    await persist(journal);
  }

  async function place(step, journal, populate) {
    const file = step.file ?? step.to;
    await touchParents(step);
    switch (step.kind) {
      case 'mkdir':
        await fs.mkdir(file, { mode: 0o700 });
        step.placed = await entry(file);
        break;
      case 'move':
        await fs.mkdir(file, { mode: 0o700 });
        step.reservation = await entry(file);
        await persist(journal);
        if (step.reviewedSource && (await inspectTree(step.from)).version !== step.reviewedSource.version) throw changed();
        await touchParents(step);
        if (!sameEntry(await entry(file), step.reservation) ||
          !sameEntry(await entry(step.from), step.source)) throw changed();
        await fs.rename(step.from, file);
        break;
      case 'link':
        await fs.symlink(step.target, step.stage, 'dir');
        step.staged = await entry(step.stage);
        await persist(journal);
        await touchParents(step);
        await fs.writeFile(file, '', { flag: 'wx', mode: 0o600 });
        step.reservation = await entry(file);
        await persist(journal);
        await touchParents(step);
        if (!sameEntry(await entry(file), step.reservation) ||
          !sameEntry(await entry(step.stage), step.staged)) throw changed();
        await fs.rename(step.stage, file);
        break;
      case 'unlink':
        await fs.writeFile(step.stage, '', { flag: 'wx', mode: 0o600 });
        step.stageReservation = await entry(step.stage);
        step.staged = step.before;
        await persist(journal);
        await touchParents(step);
        if (!sameEntry(await entry(step.stage), step.stageReservation) || !sameEntry(await entry(file), step.before) ||
          (step.previous !== undefined && await fs.readFile(file, 'utf8') !== step.previous)) throw changed();
        await fs.rename(file, step.stage);
        break;
      case 'manifest':
        await fs.writeFile(step.stage, JSON.stringify(step.value, null, 2) + '\n', { flag: 'wx', mode: 0o600 });
        step.staged = await entry(step.stage);
        if (step.backup) {
          await fs.link(file, step.backup);
          step.backedUp = await entry(step.backup);
        }
        await persist(journal);
        await touchParents(step);
        if (step.backup) {
          if (!sameEntry(step.backedUp, step.before) ||
            !sameEntry(await entry(file), step.before) ||
            await fs.readFile(file, 'utf8') !== step.previous) throw changed();
          await fs.rename(step.stage, file);
        } else await fs.link(step.stage, file);
        break;
      case 'install':
        await fs.mkdir(step.stage, { mode: 0o700 });
        step.staged = await entry(step.stage);
        await persist(journal);
        try {
          await populate(step.stage);
        } catch (error) {
          step.outputVersion = await folderVersion(step.stage);
          await persist(journal);
          throw error;
        }
        step.outputVersion = await folderVersion(step.stage);
        await persist(journal);
        await touchParents(step);
        await fs.mkdir(file, { mode: 0o700 });
        step.reservation = await entry(file);
        await persist(journal);
        await touchParents(step);
        if (!sameEntry(await entry(file), step.reservation) ||
          !sameEntry(await entry(step.stage), step.staged)) throw changed();
        await fs.rename(step.stage, file);
        break;
    }
    await persist(journal);
  }

  async function removeStage(file, expected, folder = false) {
    if (!file) return;
    const found = await entry(file);
    if (!found) return;
    if (!sameEntry(found, expected)) throw blocked(file);
    if (folder) await fs.rm(file, { recursive: true });
    else await fs.unlink(file);
  }

  async function reverse(step) {
    const file = step.file ?? step.to;
    const actual = await entry(file);
    await touchParents(step).catch(() => { throw blocked(path.dirname(file)); });
    switch (step.kind) {
      case 'move':
        if (sameEntry(actual, step.source)) {
          if (await entry(step.from)) throw blocked(step.from);
          await moveWithoutReplacing(file, step.from, step.source);
        } else if (actual && sameEntry(actual, step.reservation)) {
          await fs.rmdir(file);
        } else if (actual || !sameEntry(await entry(step.from), step.source)) {
          throw blocked(file);
        }
        break;
      case 'mkdir':
        if (actual) {
          if (!sameEntry(actual, step.placed)) throw blocked(file);
          await fs.rmdir(file);
        }
        break;
      case 'install':
        if (actual && sameEntry(actual, step.staged)) {
          if (await folderVersion(file) !== step.outputVersion) throw blocked(file);
          if (await entry(step.stage)) throw blocked(step.stage);
          await moveWithoutReplacing(file, step.stage, step.staged);
        } else if (actual && sameEntry(actual, step.reservation)) await fs.rmdir(file);
        else if (actual) throw blocked(file);
        break;
      case 'link':
        if (actual && (sameEntry(actual, step.staged) || sameEntry(actual, step.reservation))) await fs.unlink(file);
        else if (actual && step.staged) throw blocked(file);
        break;
      case 'unlink':
        if (!actual && sameEntry(await entry(step.stage), step.before))
          await moveWithoutReplacing(step.stage, file, step.before);
        else if (!sameEntry(actual, step.before)) throw blocked(file);
        break;
      case 'manifest':
        if (actual && sameEntry(actual, step.staged)) {
          if (await fs.readFile(file, 'utf8') !== JSON.stringify(step.value, null, 2) + '\n')
            throw blocked(file);
          if (step.backup) {
            if (!sameEntry(await entry(step.backup), step.before)) throw blocked(step.backup);
            await fs.rename(step.backup, file);
          } else await fs.unlink(file);
        } else if (!sameEntry(actual, step.before)) throw blocked(file);
        break;
    }
    await cleanup(step);
  }

  async function cleanup(step) {
    if (!step.stage) return;
    await touchParents(step).catch(() => { throw blocked(path.dirname(step.stage)); });
    if (step.kind === 'install' && await entry(step.stage)) {
      if (!step.outputVersion) return;
      if (await folderVersion(step.stage) !== step.outputVersion) throw blocked(step.stage);
    }
    const present = await entry(step.stage);
    const expected = sameEntry(present, step.stageReservation) ? step.stageReservation : step.staged;
    if (step.kind === 'unlink' && step.previous !== undefined && sameEntry(present, step.before) &&
      await fs.readFile(step.stage, 'utf8') !== step.previous) throw blocked(step.stage);
    if (step.backup && sameEntry(await entry(step.backup), step.backedUp) &&
      await fs.readFile(step.backup, 'utf8') !== step.previous) throw blocked(step.backup);
    await removeStage(step.stage, expected, step.kind === 'install');
    await removeStage(step.backup, step.backedUp);
  }

  async function finish(journal, committed) {
    if (committed) {
      for (const step of journal.steps) await cleanup(step);
    } else {
      while (journal.steps.length) {
        const step = journal.steps.at(-1);
        await reverse(step);
        await checkpoint(`rollback:${step.kind}`);
        journal.steps.pop();
        await persist(journal);
      }
    }
    const own = JSON.parse(await fs.readFile(journalFile, 'utf8'));
    if (own.id !== journal.id) throw recoveryError();
    await fs.unlink(journalFile);
  }

  let recovery = null;

  async function recover(lastOperation) {
    let release;
    try {
      const record = await entry(journalFile);
      if (!record) return;
      release = await lock();
      const current = await entry(journalFile);
      if (!current) return;
      if (current.type !== 'file') throw recoveryError();
      const journal = JSON.parse(await fs.readFile(journalFile, 'utf8'));
      if (journal?.version !== 1 || typeof journal.id !== 'string' || !Array.isArray(journal.steps))
        throw recoveryError();
      await finish(journal, journal.id === (typeof lastOperation === 'function' ? await lastOperation() : lastOperation));
      recovery = null;
    } catch (error) {
      recovery = ['RECOVERY_BLOCKED', 'LIBRARY_BUSY'].includes(error.code) ? error : recoveryError();
    } finally {
      await release?.();
    }
  }

  function assertReady() {
    if (recovery) throw recovery;
  }

  let guarded = false;

  async function guard(operation) {
    assertReady();
    const release = await lock();
    guarded = true;
    try {
      return await operation();
    } finally {
      guarded = false;
      await release();
    }
  }

  async function run(id, operations, commit, populate) {
    if (guarded) return transact(id, operations, commit, populate);
    return guard(() => transact(id, operations, commit, populate));
  }

  async function transact(id, operations, commit, populate) {
    const journal = { version: 1, id, steps: [] };
    try {
      await fs.writeFile(journalFile, JSON.stringify(journal), { flag: 'wx', mode: 0o600 });
    } catch (error) {
      if (error.code === 'EEXIST') throw recoveryError();
      throw error;
    }
    let committed = false;
    try {
      for (const [index, operation] of operations.entries()) {
        const step = { ...operation };
        await prepare(step, journal, index);
        await place(step, journal, populate);
        await checkpoint(step.kind);
      }
      await commit(journal.steps);
      committed = true;
      await checkpoint('commit');
      await finish(journal, true);
    } catch (error) {
      try {
        await finish(journal, committed);
      } catch (failure) {
        recovery = failure.code === 'RECOVERY_BLOCKED' ? failure : recoveryError();
        throw recovery;
      }
      throw error;
    }
  }

  return { run, guard, recover, assertReady, recovery: () => recovery?.message ?? null };
}
