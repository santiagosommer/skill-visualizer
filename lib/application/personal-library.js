import { fail } from '../domain/skills.js';
import { automaticCompatibility, clients, clientNames, compatibility, portableName, selection, selectsClient, targets, validateManifest } from '../domain/personal-library.js';

const emptyDevice = () => ({ active: null, clients: {}, libraries: {}, adoptedIds: {} });
const stale = () => fail('The reviewed files or settings changed. Make a new review.', 409, 'STALE_REVIEW');
const conflict = (message) => fail(message, 409, 'LIBRARY_CONFLICT');
const cancelled = () => fail('Select the required rows or cancel the operation.');

export function createPersonalWorkflows({ port, getState, commitState, overview, newId, now }) {
  const reviews = new Map();
  const device = () => getState().personalLibrary ?? emptyDevice();
  const current = () => port.active(device());
  const owner = (local, libraryId) => local.libraries[libraryId];
  const selectClients = (value, local, reviewed) => targets(value, local.clients, reviewed);
  const linkOwner = (local, root, id, client) => owner(local, root.value.id)?.links?.[id]?.[client];
  const finding = (entry) => [entry?.identity, entry?.target, entry?.stamp];
  const physical = (entry) => [entry?.identity, entry?.target];
  const finalRow = (id, label, details = {}) => ({ id, label, enabled: true, required: true, ...details });
  const rootFact = (root) => root && [root.root, root.hash, physical(root.location.parent),
    root.location.missing, physical(root.skills.parent), root.skills.missing, finding(root.stat)];

  function withLedger(root, local, items) {
    const known = new Set(items.map(({ id }) => id));
    const orphaned = Object.entries(owner(local, root.value.id)?.links ?? {}).flatMap(([id, records]) => {
      if (known.has(id)) return [];
      const name = Object.values(records).find((record) => record.name)?.name;
      return name ? [{ id, name, folder: port.target(root, name), selection: null, status: 'untracked' }] : [];
    });
    return [...items, ...orphaned];
  }

  async function profiles() {
    return Object.fromEntries(await Promise.all(clients.map(async (client) => [client, await port.clientRoot(client)])));
  }

  async function settings() {
    const local = device();
    const root = await port.active(local, false);
    const candidates = root?.value ? withLedger(root, local, await port.inventory(root)) : [];
    const destinations = await profiles();
    const available = clients.map((client) => ({
      id: client,
      name: clientNames[client],
      path: destinations[client].directory,
      connected: !!local.clients[client],
      automatic: automaticCompatibility(local.clients[client]),
      detected: destinations[client].detected,
      evidence: local.clients[client]?.evidence ?? {},
      safe: destinations[client].safe,
      error: destinations[client].error,
      documented: client === 'claude'
    }));
    return {
      root: local.active?.root ?? null,
      libraryId: root?.value?.id ?? null,
      error: root?.error ?? null,
      recovery: port.recovery(),
      clients: available,
      skills: await Promise.all(candidates.map(async (item) => {
        const desired = item.selection ? selectClients(item.selection, local, true) : [];
        const links = await Promise.all(clients.map(async (client) => {
          const link = await port.link(destinations[client], item, linkOwner(local, root, item.id, client));
          return {
            client,
            path: link.file,
            target: link.target,
            status: link.status,
            desired: desired.includes(client),
            owned: !!link.owned,
            connected: !!local.clients[client],
            runtime: 'unverified'
          };
        }));
        return { id: item.id, name: item.name, folder: item.folder, status: item.status, selection: item.selection, links };
      }))
    };
  }

  function scope(local, root) {
    const id = root.value.id;
    const library = { root: root.root, links: {}, ...local.libraries[id] };
    library.root = root.root;
    local.libraries[id] = library;
    return library;
  }

  async function run(plan, selected, extra = {}, install) {
    const local = plan.local;
    const imports = plan.imports?.filter(({ row }) => selected.has(row.id)) ?? [];
    if (imports.length) {
      const entries = [...plan.root.value.skills];
      for (const imported of imports) {
        plan.steps.push(imported.move);
        entries.push(imported.entry);
        local.adoptedIds[imported.entry.id] = true;
      }
      manifestWith(plan, entries);
      scope(local, plan.root).ids = entries.map(({ id }) => id);
    }
    const operations = [...plan.steps];
    const initialized = new Set();
    const linkOps = plan.links.filter((link) => selected.has(link.row.id));
    const library = plan.root?.value ? scope(local, plan.root) : null;
    if (library) {
      for (const link of linkOps) {
        const { client, profile, file, skill, operation, found, target } = link;
        if (operation === 'create' && !initialized.has(client)) {
          operations.push(...port.directorySteps(profile));
          initialized.add(client);
        }
        if (operation === 'remove' || operation === 'retarget') {
          operations.push({ kind: 'unlink', file, before: found, parent: profile.parent });
          if (library.links[skill.id]) delete library.links[skill.id][client];
        }
        if (operation === 'create' || operation === 'retarget') {
          operations.push({
            kind: 'link', file, target, client, skillId: skill.id, skillName: skill.name,
            ...(!profile.missing.length ? { parent: profile.parent } : {})
          });
        }
      }
    }

    const operationId = newId();
    await port.run(operationId, operations, async (completed) => {
      if (plan.activate) {
        const root = await port.inspectRoot(plan.root.root);
        local.active = port.libraryRoot(root);
      }
      for (const step of completed) {
        if (step.kind !== 'link') continue;
        const ledger = library.links[step.skillId] ??= {};
        ledger[step.client] = { name: step.skillName, link: step.staged, parent: step.parents[step.file.slice(0, step.file.lastIndexOf('/'))] };
      }
      await commitState({
        ...getState(),
        ...extra,
        personalLibrary: local,
        libraryOperation: operationId
      });
    }, install ? (directory) => port.populate(directory, install) : undefined);
  }

  async function linkPlan(plan, item, client, desired, profile, options = {}) {
    const { root, local } = plan;
    const record = linkOwner(local, root, item.id, client);
    const alias = options.alias;
    const actual = await port.link(profile, item, record);
    if (options.foreignOnly && actual.status !== 'foreign-matching') return;
    const target = options.target ?? item.folder;
    let operation;
    let status = actual.status;
    let message;
    if (alias) {
      if (!profile.safe || !port.equal(actual.found, alias.found) || !port.equal(profile.parent, alias.parent))
        throw stale();
      operation = desired ? 'retarget' : 'remove';
      status = 'legacy-alias';
    } else if (options.skip) {
      status = 'pending';
      message = options.skip;
    } else if (actual.owned && (!desired || actual.target !== target)) {
      operation = desired ? 'retarget' : 'remove';
    } else if (desired && actual.status === 'missing') {
      operation = 'create';
    } else if (actual.status === 'conflict' || actual.status === 'unsafe') {
      message = actual.message ?? 'An existing folder or link occupies this path.';
    } else if (actual.status === 'foreign-matching') {
      message = desired ? 'Existing link points here. It remains under its current ownership.'
        : 'This external link will remain in place. The client may still load this skill.';
    }
    if (operation === 'create' && options.sourceClient === client) operation = undefined;
    if (options.sourceClient === client && desired && !alias) {
      operation = 'create';
      status = 'native-move';
      message = 'The reviewed original moves before this link is created.';
    }
    const trial = desired && !!local.clients[client] && !automaticCompatibility(local.clients[client]);
    const row = {
      id: `link:${item.id}:${client}`,
      label: `${clientNames[client]} · ${item.name}`,
      path: actual.file, target, status,
      ...(options.group ? { group: options.group } : {}),
      ...(options.required && operation ? { required: true } : {}),
      checked: !trial && !alias,
      enabled: !!operation,
      message: alias
        ? desired
          ? `Replace the reviewed link to ${alias.found.target} and manage the new link.`
          : `Remove the reviewed link to ${alias.found.target} as part of the move.`
        : message ?? (trial && operation ? 'Trial link. Runtime loading is unverified.' : undefined),
      operation
    };
    plan.rows.push(row);
    plan.links.push({
      row, client, profile, file: actual.file, skill: item, operation, found: actual.found, target,
      fact: [profile.safe, physical(profile.parent), profile.missing,
        physical(actual.found), physical(item.info), finding(item.mainInfo), operation, target]
    });
  }

  function entryIn(plan, id) {
    const item = plan.items.find((value) => value.id === id);
    if (!item) throw fail('The skill is no longer available. Refresh the files.', 404);
    return item;
  }

  function manifestWith(plan, entries) {
    const value = validateManifest({ ...plan.root.value, skills: entries });
    plan.steps.push(port.manifestStep(plan.root, value));
  }

  async function prepareRoot(plan, input) {
    const destination = await port.inspectRoot(input.path);
    plan.binding.push(rootFact(destination));
    if (input.action === 'open') {
      if (!destination.value || destination.skills.missing.length)
        throw conflict('Choose an existing library with a manifest and a skills folder.');
      const known = owner(plan.local, destination.value.id);
      if (known?.root && known.root !== destination.root) {
        const previous = await port.inspectRoot(known.root);
        if (previous.value?.id === destination.value.id)
          throw conflict('This library is already registered at another location. Use Relocate to move it.');
      }
      const seen = await overview();
      const assets = await port.inventory(destination);
      for (const item of destination.value.skills) {
        const physicalItem = assets.find((asset) => asset.id === item.id);
        if (seen.skills.some((value) => value.id === item.id && value.path !== physicalItem?.main))
          throw conflict(`A skill ID is already used by a different original: ${item.path}`);
        if (Object.entries(plan.local.libraries).some(([id, value]) =>
          id !== destination.value.id && value.ids?.includes(item.id)))
          throw conflict(`A skill ID already belongs to another library: ${item.path}`);
      }
      plan.root = destination;
      plan.rows.push(finalRow('root', 'Open library', { path: destination.root }));
      for (const item of assets) {
        plan.rows.push({ id: `inventory:${item.id}`, label: item.name, path: item.folder, status: item.status, enabled: false });
      }
      scope(plan.local, destination).ids = destination.value.skills.map(({ id }) => id);
    } else {
      if (destination.value) throw conflict('That folder already has a library. Use Open existing library.');
      if (plan.local.active && port.overlaps(destination.root, plan.local.active.root))
        throw conflict('Choose a destination separate from the current library.');
      const manifest = { version: 1, id: input.libraryId, skills: [] };
      plan.steps.push(...port.directorySteps(destination.skills), port.manifestStep(destination, manifest));
      plan.root = { ...destination, value: manifest };
      plan.rows.push(finalRow('root', 'Create library manifest', { path: destination.manifest }));
      for (const item of await port.inventory(plan.root)) {
        plan.rows.push({ id: `inventory:${item.id}`, label: item.name, path: item.folder, status: 'pending', enabled: false });
      }
    }
    plan.activate = true;
  }

  async function relocate(plan, input) {
    const source = plan.root;
    const destination = await port.inspectRoot(input.path);
    if (destination.value || Object.values(plan.local.libraries).some(({ root }) => port.overlaps(destination.root, root)))
      throw conflict('Choose a destination separate from every known library.');
    for (const candidate of await port.inventory(destination))
      if (candidate.status === 'pending') throw conflict(`A skill already exists at the destination: ${candidate.folder}`);
    plan.binding.push(rootFact(destination));
    plan.rows.push(finalRow('root', 'Move library manifest', { path: source.manifest, target: destination.manifest }));
    plan.steps.push(...port.directorySteps(destination.skills));
    const snapshot = await overview();
    const destinations = await profiles();
    for (const item of withLedger(source, plan.local, plan.items).filter(({ status }) => status === 'untracked')) {
      for (const client of clients) {
        const actual = await port.link(destinations[client], item, linkOwner(plan.local, source, item.id, client));
        if (actual.owned) throw conflict(`Review the pending link before relocating: ${actual.file}`);
      }
    }
    for (const item of plan.items) {
      if (!item.main) throw conflict(`Restore the registered skill folder before relocating: ${item.folder}`);
      const contents = await port.tree(item.folder);
      const target = port.target(destination, item.name);
      if (await port.entry(target)) throw conflict(`The destination is occupied: ${target}`);
      plan.binding.push([item.id, contents.version, finding(contents.source), target]);
      const catalogItem = snapshot.skills.find(({ id }) => id === item.id);
      const aliases = new Set(catalogItem?.locations.filter((location) => location !== item.main).map((location) => location.slice(0, location.lastIndexOf('/'))));
      for (const client of clients) {
        const actual = await port.link(destinations[client], item, linkOwner(plan.local, source, item.id, client));
        if (actual.owned) {
          aliases.delete(actual.file);
          await linkPlan(plan, item, client, true, destinations[client], { target, required: true });
        }
      }
      if (aliases.size) throw conflict(`Relocation would break an unowned link: ${[...aliases][0]}`);
      plan.rows.push(finalRow(`move:${item.id}`, item.name, { path: item.folder, target }));
      plan.steps.push(port.moveStep(item.folder, target, contents.source, destination.skills));
    }
    plan.steps.push(port.manifestStep(destination, source.value), {
      kind: 'unlink', file: source.manifest, before: source.stat, parent: source.location.parent, previous: source.raw
    });
    plan.root = { ...destination, value: source.value };
    plan.activate = true;
  }

  async function prepareSkill(plan, input) {
    let item;
    let aliases = [];
    let sourceClient;
    const value = selection(input.selection);
    if (input.action === 'adopt') {
      const snapshot = await overview();
      const initial = snapshot.skills.find(({ id }) => id === input.id);
      if (!initial) throw fail('The skill is no longer available.', 404);
      const original = await port.adoption(initial);
      if (original.aliases.length && !input.migrateAliases)
        throw conflict('This skill has client links. Choose “Review existing client aliases” to include their exact paths in the review.');
      aliases = original.aliases;
      sourceClient = clients.find((client) => port.target({ skills: { directory: port.endpoints[client] } }, original.name) === original.folder);
      const folder = port.target(plan.root, original.name);
      if (await port.entry(folder)) throw conflict(`The library already contains: ${folder}`);
      item = { id: initial.id, name: original.name, relative: `skills/${original.name}`, folder };
      plan.rows.push(finalRow('skill', 'Move original folder', { path: original.folder, target: folder }));
      plan.binding.push([initial.id, original.version, finding(original.source), original.aliases.map(({ file, found, parent }) => [file, physical(found), physical(parent)])]);
      plan.steps.push(port.moveStep(original.folder, folder, original.source, plan.root.skills));
      plan.local.adoptedIds[initial.id] = true;
    } else {
      item = entryIn(plan, input.id);
      if (input.action === 'register' ? item.status !== 'pending' : item.status !== 'registered')
        throw conflict('This skill is unavailable for the selected operation.');
      const contents = await port.tree(item.folder);
      plan.binding.push([item.id, item.status, contents.version, finding(contents.source)]);
      plan.rows.push(finalRow('skill', input.action === 'register' ? 'Register library folder' : 'Save client selection', { path: item.folder }));
    }

    const entries = plan.root.value.skills.filter(({ id }) => id !== item.id);
    entries.push({ id: item.id, path: item.relative, selection: value });
    manifestWith(plan, entries);
    scope(plan.local, plan.root).ids = entries.map(({ id }) => id);
    const destinations = await profiles();
    const desired = selectClients(value, plan.local, true);
    for (const client of clients) {
      const alias = aliases.find((candidate) => candidate.client === client);
      const existing = linkOwner(plan.local, plan.root, item.id, client);
      const foreignOnly = !desired.includes(client) && !alias && !existing;
      if (foreignOnly && !(input.action === 'policy' && selectsClient(item.selection, client) && !selectsClient(value, client))) continue;
      await linkPlan(plan, item, client, desired.includes(client), destinations[client], {
        alias, sourceClient, required: !!alias, foreignOnly
      });
    }
  }

  async function prepareImports(plan, input, profile, selected) {
    const { client } = input;
    if (selected && ![...selected].some((id) => id.startsWith('adopt:'))) return;
    plan.inventory = plan.inventory.map((candidate) => candidate.kind === 'link'
      ? { ...candidate, message: 'Only original skill folders can be imported.' }
      : candidate);
    const native = plan.inventory.filter(({ kind }) => kind === 'native');
    if (!native.length) return;
    const snapshot = await overview();
    const byPath = new Map(snapshot.skills.map((item) => [item.path, item]));
    const names = new Set((await port.libraryNames(plan.root)).map(portableName));
    for (const item of plan.items) names.add(portableName(item.name));
    const sourceNames = new Set();
    for (const item of native) {
      const name = portableName(item.name);
      if (sourceNames.has(name)) names.add(name);
      sourceNames.add(name);
    }
    const reservedIds = new Set(Object.values(plan.local.libraries).flatMap((library) => library.ids ?? []));
    for (const archive of getState().archives) reservedIds.add(archive.skillId);
    const value = selection(input.importMode === 'client' ? { mode: 'explicit', clients: [client] } : { mode: 'all' });
    const otherClients = selectClients(value, plan.local, true).filter((target) => target !== client);
    const destinations = await profiles();
    const skipped = [];
    for (const candidate of plan.inventory) {
      if (candidate.kind !== 'native') {
        skipped.push(candidate);
        continue;
      }
      const item = byPath.get(`${candidate.path}/SKILL.md`);
      if (selected && !selected.has(`adopt:${item?.id}`)) continue;
      const target = port.target(plan.root, candidate.name);
      let original;
      let move;
      try {
        if (!item?.library?.adoptable) throw conflict('This folder is unavailable for adoption.');
        if (names.has(portableName(candidate.name)) || await port.entry(target))
          throw conflict(`A skill or folder has the same library destination: ${target}`);
        if (reservedIds.has(item.id)) throw conflict('This skill ID already belongs to a library or archive.');
        original = await port.adoption(item);
        if (original.aliases.length)
          throw conflict('This skill already has links in other locations. Open the skill to review adoption individually.');
        move = port.moveStep(original.folder, target, original.source, plan.root.skills,
          { version: original.version, parent: profile.parent });
      } catch (error) {
        if (![403, 409].includes(error.status) && !['ENOENT', 'EACCES', 'EPERM'].includes(error.code)) throw error;
        skipped.push({ ...candidate, message: error.message });
        continue;
      }
      const skill = { id: item.id, name: candidate.name, folder: target };
      const row = {
        id: `adopt:${skill.id}`, operation: 'adopt', label: skill.name, path: original.folder,
        target, enabled: true, checked: automaticCompatibility(plan.local.clients[client])
      };
      plan.rows.push(row);
      plan.imports.push({ row, move, entry: { id: skill.id, path: `skills/${skill.name}`, selection: value } });
      plan.links.push({
        row, client, profile, file: original.folder, skill, operation: 'create', target,
        fact: [original.folder, target, finding(original.source), original.version]
      });
      for (const other of otherClients)
        await linkPlan(plan, skill, other, true, destinations[other], { group: row.id });
    }
    plan.inventory = skipped;
  }

  async function prepareClient(plan, input, selected) {
    if (!clients.includes(input.client)) throw fail('Select a supported client.');
    const client = input.client;
    const profile = await port.clientRoot(client);
    const connecting = input.action === 'connect';
    if (input.importMode !== undefined && (!connecting || !['client', 'all'].includes(input.importMode)))
      throw fail('Choose this client or all connected clients for imported skills.');
    if (!profile.safe && connecting) throw conflict(profile.error);
    if (connecting) {
      const evidence = compatibility(client, input.evidence, input.reviewedAt);
      plan.local.clients[client] = {
        ...(evidence.status ? { status: evidence.status } : {}),
        evidence: {
          ...plan.local.clients[client]?.evidence,
          [evidence.surface ?? (evidence.documented ? 'documented' : 'general')]: evidence
        }
      };
    } else {
      if (!plan.local.clients[client]) throw conflict('That client is already disconnected.');
      delete plan.local.clients[client];
    }
    plan.inventory = await port.clientInventory(profile);
    if (connecting) {
      const registered = new Map(plan.items.filter(({ main, selection }) => main && selection)
        .map((item) => [item.name, item]));
      const visible = await Promise.all(plan.inventory.map(async (entry) => {
        const item = entry.kind === 'link' && registered.get(entry.name);
        const ownership = item && linkOwner(plan.local, plan.root, item.id, client);
        if (!ownership) return entry;
        const link = await port.link(profile, item, ownership);
        return link.status === 'owned' ? null : entry;
      }));
      plan.inventory = visible.filter(Boolean);
    }
    plan.binding.push([client, profile.safe, physical(profile.parent), profile.missing]);
    plan.rows.push(finalRow('client', `${connecting ? 'Connect' : 'Disconnect'} ${clientNames[client]}`, { path: profile.directory }));
    if (connecting && input.importMode) await prepareImports(plan, input, profile, selected);
    const candidates = connecting ? plan.items : withLedger(plan.root, plan.local, plan.items);
    for (const item of candidates) {
      if (connecting && (!item.main || !item.selection || !selectsClient(item.selection, client))) continue;
      if (!connecting && !linkOwner(plan.local, plan.root, item.id, client)) continue;
      await linkPlan(plan, item, client, connecting, profile, { required: !connecting });
    }
  }

  async function reconcile(plan, input) {
    const items = input.id ? [entryIn(plan, input.id)] : withLedger(plan.root, plan.local, plan.items);
    const destinations = await profiles();
    for (const item of items) {
      const desired = item.selection ? selectClients(item.selection, plan.local, true) : [];
      for (const client of clients) {
        if (!desired.includes(client) && !linkOwner(plan.local, plan.root, item.id, client)) continue;
        await linkPlan(plan, item, client, desired.includes(client), destinations[client], {
          skip: !item.main && desired.includes(client) ? 'The original skill folder is missing.' : undefined
        });
      }
    }
  }

  async function prepare(input, selected) {
    port.assertReady();
    const local = structuredClone(device());
    const plan = { local, rows: [], links: [], imports: [], steps: [], binding: [local.active], items: [] };
    if (['create', 'open'].includes(input.action)) {
      await prepareRoot(plan, input);
    } else {
      plan.root = await current();
      if (!plan.root) throw conflict('Choose a library folder in Settings first.');
      plan.binding.push(rootFact(plan.root), device().clients);
      plan.items = await port.inventory(plan.root);
      if (input.action === 'relocate') await relocate(plan, input);
      else if (['connect', 'disconnect'].includes(input.action)) await prepareClient(plan, input, selected);
      else if (['adopt', 'register', 'policy'].includes(input.action)) await prepareSkill(plan, input);
      else if (input.action === 'reconcile') await reconcile(plan, input);
      else throw fail('Unknown library operation.');
    }
    return plan;
  }

  async function review(payload) {
    const input = { ...payload, libraryId: newId(), reviewedAt: now() };
    const plan = await prepare(input);
    const token = newId();
    const expires = Date.now() + 10 * 60 * 1000;
    for (const [key, value] of reviews) if (value.expires <= Date.now()) reviews.delete(key);
    if (reviews.size >= 50) reviews.delete(reviews.keys().next().value);
    reviews.set(token, { input, binding: plan.binding, rows: plan.rows, links: plan.links, expires });
    return { token, action: input.action, rows: plan.rows, inventory: plan.inventory ?? [] };
  }

  async function apply({ token, rows }) {
    const review = reviews.get(token);
    reviews.delete(token);
    if (!review || review.expires <= Date.now()) throw stale();
    const enabled = new Set(review.rows.filter((row) => row.enabled).map((row) => row.id));
    if (!Array.isArray(rows) || new Set(rows).size !== rows.length || rows.some((id) => !enabled.has(id))) throw cancelled();
    const selected = new Set(rows);
    if (review.rows.some((row) => (row.required && !selected.has(row.id)) ||
      (row.group && selected.has(row.id) && !selected.has(row.group)))) throw cancelled();
    const plan = await prepare(review.input, selected).catch((error) => {
      if (error.status === 409 || error.status === 404) throw stale();
      throw error;
    });
    if (JSON.stringify(plan.binding) !== JSON.stringify(review.binding) ||
      plan.rows.some((row) => row.required && !selected.has(row.id))) throw stale();
    const pending = [];
    const currentLinks = new Map(plan.links.map((link) => [link.row.id, link]));
    for (const link of review.links.filter(({ row }) => selected.has(row.id))) {
      const current = currentLinks.get(link.row.id);
      if (JSON.stringify(current?.fact) !== JSON.stringify(link.fact)) {
        if (link.row.required || link.row.operation === 'adopt') throw stale();
        pending.push(link.row.id);
        selected.delete(link.row.id);
      }
    }
    if (selected.size) await run(plan, selected);
    return { ok: true, pending, ...(review.input.id ? { id: review.input.id } : {}) };
  }

  async function install({ name, selection: selected, source, rewrite }, content, copiedFrom) {
    const root = await current();
    const local = structuredClone(device());
    const value = selection(selected);
    const skill = { id: newId(), name, folder: port.target(root, name), relative: `skills/${name}` };
    if (await port.entry(skill.folder)) throw conflict('A skill folder already exists at this location.');
    const plan = { root, local, rows: [], links: [], steps: [{ kind: 'install', file: skill.folder, parent: root.skills.parent }] };
    const entries = [...root.value.skills, { id: skill.id, path: skill.relative, selection: value }];
    manifestWith(plan, entries);
    scope(local, root).ids = entries.map(({ id }) => id);
    for (const client of selectClients(value, local)) await linkPlan(plan, skill, client, true, await port.clientRoot(client));
    const extra = copiedFrom ? { metadata: { ...getState().metadata, [skill.id]: { copiedFrom } } } : {};
    await run(plan, new Set(plan.rows.filter(({ enabled }) => enabled).map(({ id }) => id)), extra, { source, content, rewrite });
    return { id: skill.id };
  }

  async function retire(item) {
    const root = await current();
    const local = structuredClone(device());
    const plan = { root, local, items: await port.inventory(root), rows: [], links: [], steps: [] };
    const skill = entryIn(plan, item.id);
    if (skill.status !== 'registered') throw conflict('Register the skill before retiring it.');
    const contents = await port.tree(skill.folder);
    if (contents.nested) throw conflict('The folder contains another skill.');
    const aliases = new Set(item.locations.filter((location) => location !== item.path).map((location) => location.slice(0, location.lastIndexOf('/'))));
    for (const client of clients) {
      const profile = await port.clientRoot(client);
      const actual = await port.link(profile, skill, linkOwner(local, root, item.id, client));
      if (!actual.owned) continue;
      aliases.delete(actual.file);
      await linkPlan(plan, skill, client, false, profile);
    }
    if (aliases.size) throw conflict(`Retiring would break an unowned link: ${[...aliases][0]}`);
    const archiveId = newId();
    const destination = await port.archiveLocation(archiveId);
    const archive = {
      id: archiveId, skillId: item.id, name: item.name, originalPath: skill.folder,
      originalParent: root.skills.directory, retiredAt: now(), locations: item.locations,
      directory: destination.directory, libraryId: root.value.id,
      entry: root.value.skills.find(({ id }) => id === item.id),
      previousClients: plan.links.filter(({ row }) => row.enabled).map(({ client }) => client)
    };
    const parent = { ...destination, missing: destination.missing.slice(0, -1) };
    plan.steps.push(...port.directorySteps(parent),
      port.moveStep(skill.folder, archive.directory, contents.source, parent));
    manifestWith(plan, root.value.skills.filter(({ id }) => id !== item.id));
    await run(plan, new Set(plan.rows.filter(({ enabled }) => enabled).map(({ id }) => id)), {
      archives: [...getState().archives, archive]
    });
    return { id: archiveId };
  }

  async function restore(archive) {
    const root = await current();
    if (!root || root.value.id !== archive.libraryId)
      throw conflict('Open the library that owns this archive before restoring it.');
    const folderName = archive.entry.path.slice(7);
    const folder = port.target(root, folderName);
    if (await port.entry(folder)) throw conflict('The restore location is occupied.');
    const original = await port.archiveLocation(archive.id);
    if (original.directory !== archive.directory || original.missing.length)
      throw conflict('The retired folder is missing.');
    const contents = await port.tree(original.directory);
    const local = structuredClone(device());
    const skill = { id: archive.skillId, name: folderName, folder };
    const plan = { root, local, rows: [], links: [], steps: [
      port.moveStep(archive.directory, folder, contents.source, root.skills)
    ] };
    manifestWith(plan, [...root.value.skills, archive.entry]);
    for (const client of selectClients(archive.entry.selection, local).filter((value) => archive.previousClients.includes(value)))
      await linkPlan(plan, skill, client, true, await port.clientRoot(client));
    await run(plan, new Set(plan.rows.filter(({ enabled }) => enabled).map(({ id }) => id)), {
      archives: getState().archives.filter(({ id }) => id !== archive.id)
    });
    return { id: archive.skillId };
  }

  return { settings, browseFolders: ({ path }) => port.browseFolders(path), review, apply, install, retire, restore, configured: () => !!device().active };
}
