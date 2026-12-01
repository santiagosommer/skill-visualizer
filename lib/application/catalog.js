export function createCatalog({ scan, state, version, publish }) {
  let sequence = 0;
  let generation = 0;
  let observedVersion = version();
  let active = false;
  let status = 'idle';
  let error = null;
  let snapshot = empty();

  function empty() {
    const current = state();
    return {
      skills: [],
      instructions: [],
      projects: current.projects,
      archives: current.archives.map(
        ({ directory, aliases, entry, previousClients, ...archive }) => archive
      ),
      warnings: []
    };
  }

  function start() {
    snapshot = {
      ...snapshot,
      projects: state().projects,
      archives: empty().archives
    };
    const job = ++generation;
    const startedVersion = version();
    observedVersion = startedVersion;
    active = true;
    status = 'scanning';
    error = null;
    sequence++;
    const valid = () => generation === job && version() === startedVersion;
    Promise.resolve().then(async () => {
      try {
        const result = await scan(state(), {
          onProgress(partial) {
            if (!valid()) return;
            const combine = (key) => [
              ...new Map(
                [...snapshot[key], ...partial[key]].map((item) => [
                  item.id,
                  item
                ])
              ).values()
            ];
            snapshot = {
              ...partial,
              skills: combine('skills'),
              instructions: combine('instructions')
            };
            publish(snapshot);
            sequence++;
          }
        });
        if (!valid()) return;
        snapshot = result;
        publish(result, true);
        status = 'complete';
      } catch {
        if (!valid()) return;
        status = 'error';
        error =
          'Could not finish discovery. Your current files are still available. Retry the scan.';
      } finally {
        if (generation === job) {
          active = false;
          sequence++;
        }
      }
    });
  }

  function read({ revision } = {}) {
    if (observedVersion !== version()) {
      generation++;
      active = false;
      status = 'idle';
      snapshot = empty();
      sequence++;
    }
    if (status === 'idle') start();
    const scan = { status, revision: sequence, error };
    return Number(revision) === sequence
      ? { unchanged: true, scan }
      : { ...snapshot, scan };
  }

  function refresh() {
    if (observedVersion !== version()) return read();
    if (!active) start();
    return read();
  }

  return { read, refresh };
}
